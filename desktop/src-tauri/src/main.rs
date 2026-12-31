#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod shell;
mod speech;
mod typing;

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use translator_core::{app::App, logging, settings::Settings};

pub struct Ctx {
    pub app: Arc<App>,
    pub capture: Arc<audio::Capture>,
    pub voice: speech::Voice,
    /// "stopped", "loading", "listening", "speech" or "paused"
    pub state: Mutex<String>,
    /// The overlay shows nothing now, so clicks go through it.
    pub overlay_empty: AtomicBool,
    /// Except in this square at its upper left, where the sphere is (pixels; 0: no sphere).
    pub overlay_ball: AtomicI32,
    pub bad_hotkeys: Mutex<Vec<String>>,
    pub update: Mutex<Option<String>>,
}

type Res = Result<Value, String>;

fn snapshot(h: &AppHandle) -> Value {
    let c = h.state::<Ctx>();
    let source = c.capture.source.lock().unwrap().clone();
    let devices = c.capture.devices.lock().unwrap().clone();
    let mut v = c.app.snapshot();
    let own = json!({
        "version": h.package_info().version.to_string(),
        "state": *c.state.lock().unwrap(),
        "source": source,
        "muted": c.capture.muted.load(Ordering::Relaxed),
        "devices": devices,
        "voices": speech::languages(),
        "bad_hotkeys": *c.bad_hotkeys.lock().unwrap(),
        "system_locale": system_locale(),
        "update": *c.update.lock().unwrap(),
    });
    v.as_object_mut().expect("object").extend(own.as_object().expect("object").clone());
    v
}

pub fn system_locale() -> String {
    static L: OnceLock<String> = OnceLock::new();
    L.get_or_init(|| {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;
        let mut b = [0u16; 85];
        let n = unsafe { GetUserDefaultLocaleName(&mut b) };
        String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
    })
    .clone()
}

/// Everything the windows can ask for.
#[tauri::command(async)]
fn call(h: AppHandle, method: String, args: Option<Value>) -> Res {
    let c = h.state::<Ctx>();
    let a = args.unwrap_or(Value::Null);
    let text = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let on = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or_default();
    match method.as_str() {
        "snapshot" => return Ok(snapshot(&h)),
        "export" => {
            let ext = if text("format") == "srt" { "srt" } else { "txt" };
            return save(&h, &format!("subtitles.{ext}"), ext, || core_text(&c.app, "export_text", &a));
        }
        "save_logs" => return save(&h, "audio-translator-log.txt", "txt", || core_text(&c.app, "logs_text", &a)),
        "copy" => {
            use tauri_plugin_clipboard_manager::ClipboardExt;
            h.clipboard().write_text(text("text")).map_err(|e| e.to_string())?
        }
        "open_logs" => {
            use tauri_plugin_opener::OpenerExt;
            h.opener().open_path(c.app.logs_dir().to_string_lossy(), None::<&str>).map_err(|e| e.to_string())?
        }
        "overlay_empty" => {
            c.overlay_empty.store(on("on"), Ordering::Relaxed);
            c.overlay_ball.store(a["ball"].as_i64().unwrap_or(0) as i32, Ordering::Relaxed);
            shell::overlay_clicks(&h);
        }
        "overlay_edit" => drop(h.emit("core", json!({"type": "edit", "on": on("on")}))),
        "mute" => c.capture.mute(&c.app.settings().audio.output_device, on("on"))?,
        "dictate" if on("on") => c.capture.dictate(&c.app),
        "overlay_center" => shell::overlay_center(&h),
        "show_main" => shell::show_main(&h),
        "check_update" => return apart(&h, |h| shell::check_update(h, true)).map(|v| json!(v)),
        "install_update" => apart(&h, shell::install_update)?,
        m => return c.app.call(m, &a).unwrap_or_else(|| Err(format!("unknown method {m}"))),
    }
    Ok(Value::Null)
}

/// The updater waits for its own async work, which isn't possible on the async threads that run `call`.
fn apart<T: Send + 'static>(h: &AppHandle, f: impl FnOnce(&AppHandle) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let h = h.clone();
    std::thread::spawn(move || f(&h)).join().unwrap_or_else(|_| Err("crash".into()))
}

fn core_text(app: &App, method: &str, a: &Value) -> String {
    app.call(method, a).and_then(Result::ok).and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

/// Asks where to save, then writes. `false`: the person closed the dialog.
fn save(h: &AppHandle, name: &str, ext: &str, text: impl FnOnce() -> String) -> Res {
    use tauri_plugin_dialog::DialogExt;
    let Some(p) = h.dialog().file().set_file_name(name).add_filter(ext.to_uppercase(), &[ext]).blocking_save_file() else { return Ok(json!(false)) };
    let p = p.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&p, text()).map_err(|e| e.to_string())?;
    Ok(json!(true))
}

/// Events of the core and of the capture, before they reach the windows.
fn on_event(h: &AppHandle, e: Value) {
    let kind = e["type"].as_str().unwrap_or_default();
    match kind {
        "settings" => {
            if let Ok(s) = serde_json::from_value::<Settings>(e["settings"].clone()) {
                shell::apply(h, &s);
            }
        }
        "state" => {
            if let Some(c) = h.try_state::<Ctx>() {
                *c.state.lock().unwrap() = e["state"].as_str().unwrap_or("stopped").into();
                if e["state"] == "stopped" {
                    c.capture.unmute_own();
                }
            }
            shell::refresh_tray(h);
        }
        "source" => shell::refresh_tray(h),
        "dictation" if e["state"] == "text" => {
            let (h, text) = (h.clone(), e["text"].as_str().unwrap_or_default().to_string());
            std::thread::spawn(move || {
                if !typing::enter(&text) {
                    use tauri_plugin_clipboard_manager::ClipboardExt;
                    log::warn!("the dictated text could not be typed: it is on the clipboard");
                    let _ = h.clipboard().write_text(text);
                    let _ = h.emit("core", json!({"type": "dictation", "state": "copied"}));
                }
            });
        }
        "caption" if e["done"] == true => {
            if let Some(c) = h.try_state::<Ctx>() {
                let s = c.app.settings();
                let t = e["translation"].as_str().unwrap_or_default();
                if s.speak && !t.is_empty() && c.app.running() {
                    c.voice.say(speech::Say { lang: e["tgt"].as_str().unwrap_or_default().into(), text: t.into(), rate: s.speak_rate });
                }
            }
        }
        _ => {}
    }
    let _ = h.emit("core", e);
}

fn main() {
    // --data <folder>: keep everything there (tests, portable use); --hidden: started with Windows
    let args: Vec<String> = std::env::args().collect();
    let data = args.iter().position(|a| a == "--data").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    let hidden = args.iter().any(|a| a == "--hidden");
    let builder = tauri::Builder::default();
    let builder = if data.is_some() { builder } else { builder.plugin(tauri_plugin_single_instance::init(|h, _, _| shell::show_main(h))) };
    builder
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(shell::hotkeys())
        .invoke_handler(tauri::generate_handler![call])
        .setup(move |t| {
            let h = t.handle().clone();
            let dir = match &data {
                Some(d) => d.clone(),
                None => t.path().app_local_data_dir()?,
            };
            logging::init(&dir.join("logs"), &format!("Audio Translator {}", t.package_info().version));
            let (h1, h2) = (h.clone(), h.clone());
            let app = App::new(&dir, move |e| on_event(&h1, e));
            let capture = audio::Capture::start(app.clone(), Arc::new(move |e| on_event(&h2, e)));
            let (a, c) = (app.clone(), capture.clone());
            // when Windows can't leave our voice out of the captured sound, don't listen while it plays
            let voice = speech::Voice::start(move |on| a.set_speaking(on && !c.excludes_self.load(Ordering::Relaxed)));
            t.manage(Ctx { app: app.clone(), capture, voice, state: Mutex::new("stopped".into()), overlay_empty: AtomicBool::new(true), overlay_ball: AtomicI32::new(0), bad_hotkeys: Mutex::default(), update: Mutex::default() });
            shell::create(&h, hidden, data.as_ref().map(|d| d.join("web")))?;
            let s = app.settings();
            shell::apply(&h, &s);
            if s.listen_on_start {
                app.start();
            }
            shell::watch_ball(&h)?;
            let h3 = h.clone();
            std::thread::Builder::new().name("background".into()).spawn(move || background(&h3))?;
            Ok(())
        })
        .on_window_event(shell::on_window)
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|h, e| {
            if let tauri::RunEvent::Exit = e {
                if let Some(c) = h.try_state::<Ctx>() {
                    c.app.stop();
                    c.capture.unmute_own();
                    c.app.models.quit();
                }
                log::info!("exit");
            }
        });
}

/// Watches the network's cost and, now and then, looks for a new version.
fn background(h: &AppHandle) {
    let mut n = 0u64;
    loop {
        let app = h.state::<Ctx>().app.clone();
        let s = app.settings();
        app.models.set_network(speech::metered(), s.unmetered_only);
        // 20 s after the start, then every 6 hours
        if s.check_updates && n % 1080 == 1 {
            if let Err(e) = shell::check_update(h, false) {
                log::info!("no update information: {e}");
            }
        }
        n += 1;
        std::thread::sleep(Duration::from_secs(20));
    }
}
