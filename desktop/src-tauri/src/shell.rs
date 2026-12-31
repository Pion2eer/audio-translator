//! What the app shows besides its pages: windows, tray, hotkeys, start with Windows, updates.

use crate::Ctx;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use translator_core::settings::{Hotkeys, Settings};

fn russian(s: &Settings) -> bool {
    match s.ui_language.as_str() {
        "ru" => true,
        "en" => false,
        _ => ["ru", "uk", "be", "kk"].iter().any(|l| crate::system_locale().to_lowercase().starts_with(l)),
    }
}

/// `web`: where the pages keep their data, when not in the usual place. A second copy with other data needs its own.
pub fn create(h: &AppHandle, hidden: bool, web: Option<std::path::PathBuf>) -> tauri::Result<()> {
    fn place<'a>(b: WebviewWindowBuilder<'a, Wry, AppHandle>, web: &Option<std::path::PathBuf>) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
        if let Some(d) = web { b.data_directory(d.clone()) } else { b }
    }
    place(WebviewWindowBuilder::new(h, "main", WebviewUrl::App("index.html".into())), &web).title("Audio Translator").inner_size(980.0, 700.0).min_inner_size(620.0, 460.0).visible(!hidden).build()?;
    let o = h.state::<Ctx>().app.settings().overlay;
    let w = place(WebviewWindowBuilder::new(h, "overlay", WebviewUrl::App("overlay.html".into())), &web)
        .title("Audio Translator: subtitles")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .resizable(true)
        .visible(false)
        .build()?;
    // never resized: a size that holds a few lines at this screen's scale
    let fresh = (o.width, o.height) == (900, 190);
    let (width, height) = match w.primary_monitor()? {
        Some(m) if fresh => (((900.0 * m.scale_factor()) as u32).min(m.size().width * 9 / 10), (190.0 * m.scale_factor()) as u32),
        _ => (o.width, o.height),
    };
    w.set_size(PhysicalSize::new(width, height))?;
    match (o.x, o.y) {
        (Some(x), Some(y)) if !fresh && on_a_screen(&w, x, y, o.width, o.height) => w.set_position(PhysicalPosition::new(x, y))?,
        _ => overlay_center(h),
    }
    let tray = TrayIconBuilder::with_id("tray").icon(tray_icon("stopped")).show_menu_on_left_click(false);
    tray.on_menu_event(|h, e| {
        let (h, id) = (h.clone(), e.id().0.clone());
        // stopping waits for the last phrase: not on the thread that draws the windows
        std::thread::spawn(move || menu(&h, &id));
    })
    .on_tray_icon_event(|t, e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            show_main(t.app_handle());
        }
    })
    .build(h)?;
    Ok(())
}

/// Enough of the window to grab it is on some screen (one may have been unplugged since).
fn on_a_screen(w: &WebviewWindow, x: i32, y: i32, width: u32, height: u32) -> bool {
    w.available_monitors().unwrap_or_default().iter().any(|m| {
        let (p, s) = (m.position(), m.size());
        let across = (x + width as i32).min(p.x + s.width as i32) - x.max(p.x);
        let down = (y + height as i32).min(p.y + s.height as i32) - y.max(p.y);
        across >= 80 && down >= 30
    })
}

pub fn overlay_center(h: &AppHandle) {
    let Some(w) = h.get_webview_window("overlay") else { return };
    let (Ok(Some(m)), Ok(s)) = (w.primary_monitor(), w.outer_size()) else { return };
    let x = m.position().x + (m.size().width as i32 - s.width as i32) / 2;
    let y = m.position().y + m.size().height as i32 - s.height as i32 - (90.0 * m.scale_factor()) as i32;
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

/// The overlay takes clicks only when it shows something and isn't set to let them through.
pub fn overlay_clicks(h: &AppHandle) {
    let (Some(w), Some(c)) = (h.get_webview_window("overlay"), h.try_state::<Ctx>()) else { return };
    let o = c.app.settings().overlay;
    let empty = o.auto_hide && c.overlay_empty.load(Ordering::Relaxed);
    BALL_ONLY.store(empty && !o.click_through, Ordering::Relaxed);
    let _ = w.set_ignore_cursor_events(o.click_through || (empty && !ON_BALL.load(Ordering::Relaxed)));
}

/// The window lets clicks through everywhere but on the sphere.
static BALL_ONLY: AtomicBool = AtomicBool::new(false);
static ON_BALL: AtomicBool = AtomicBool::new(false);

/// A window that lets clicks through hears nothing of the mouse, so whether it is over the sphere has to be looked up.
pub fn watch_ball(h: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, IsWindowVisible};
    let Some(w) = h.get_webview_window("overlay") else { return Ok(()) };
    let id = w.hwnd()?.0 as isize;
    let h = h.clone();
    std::thread::Builder::new().name("sphere".into()).spawn(move || loop {
        let watch = BALL_ONLY.load(Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(if watch { 40 } else { 250 }));
        let Some(c) = h.try_state::<Ctx>() else { continue };
        let (window, mut at, mut r) = (HWND(id as _), POINT::default(), RECT::default());
        // SAFETY: plain questions to Windows; one about a window that is gone just fails
        let (known, held) = unsafe { (watch && IsWindowVisible(window).as_bool() && GetCursorPos(&mut at).is_ok() && GetWindowRect(window, &mut r).is_ok(), GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0) };
        let size = c.overlay_ball.load(Ordering::Relaxed);
        let on = known && (r.left..r.left + size).contains(&at.x) && (r.top..r.top + size).contains(&at.y);
        let was = ON_BALL.load(Ordering::Relaxed);
        // not while a button is held: the sphere may be on its way somewhere, or something else be dragged across it
        if on != was && !(watch && held) {
            ON_BALL.store(on, Ordering::Relaxed);
            overlay_clicks(&h);
        }
    })?;
    Ok(())
}

pub fn show_main(h: &AppHandle) {
    if let Some(w) = h.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Brings windows, tray, hotkeys and the autostart entry in line with the settings.
pub fn apply(h: &AppHandle, s: &Settings) {
    if let Some(w) = h.get_webview_window("overlay") {
        if w.is_visible().unwrap_or(false) != s.overlay.visible {
            let _ = if s.overlay.visible { w.show() } else { w.hide() };
        }
        let _ = w.set_resizable(!s.overlay.locked);
        // full-screen programs may have put themselves above it
        let _ = w.set_always_on_top(true);
    }
    overlay_clicks(h);
    bind(h, &s.hotkeys);
    // a run with its own data folder must not change how the installed app starts
    if !std::env::args().any(|a| a == "--data") {
        use tauri_plugin_autostart::ManagerExt;
        let a = h.autolaunch();
        if a.is_enabled().unwrap_or(false) != s.autostart {
            let r = if s.autostart { a.enable() } else { a.disable() };
            if let Err(e) = r {
                log::warn!("start with Windows: {e}");
            }
        }
    }
    refresh_tray(h);
}

pub fn on_window(w: &Window, e: &WindowEvent) {
    match (w.label(), e) {
        ("main", WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            let _ = w.hide();
        }
        ("overlay", WindowEvent::CloseRequested { api, .. }) => api.prevent_close(),
        ("overlay", WindowEvent::Moved(_) | WindowEvent::Resized(_)) => {
            // saved once the window has been still for a moment
            static LAST: Mutex<u64> = Mutex::new(0);
            let n = {
                let mut l = LAST.lock().unwrap();
                *l += 1;
                *l
            };
            let w = w.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                if *LAST.lock().unwrap() != n || !w.is_visible().unwrap_or(false) {
                    return;
                }
                if let (Ok(p), Ok(s), Some(c)) = (w.outer_position(), w.outer_size(), w.try_state::<Ctx>()) {
                    c.app.patch(json!({"overlay": {"x": p.x, "y": p.y, "width": s.width, "height": s.height}}));
                }
            });
        }
        _ => {}
    }
}

// ---- actions shared by the tray and the hotkeys ----

fn act(h: &AppHandle, what: &str) {
    let app = h.state::<Ctx>().app.clone();
    let s = app.settings();
    match what {
        "toggle" if app.running() => app.stop(),
        "toggle" => app.start(),
        "pause" => app.pause(!app.paused()),
        "overlay" => drop(app.patch(json!({"overlay": {"visible": !s.overlay.visible}}))),
        "lock" => drop(app.patch(json!({"overlay": {"locked": !s.overlay.locked, "click_through": !s.overlay.locked}}))),
        "source" => drop(app.patch(json!({"audio": {"source": if s.audio.source == "mic" { "system" } else { "mic" }}}))),
        "swap" => app.swap_languages(),
        _ => {}
    }
    refresh_tray(h);
}

fn menu(h: &AppHandle, id: &str) {
    match id {
        "open" => show_main(h),
        "quit" => h.exit(0),
        "mic" | "system" => {
            h.state::<Ctx>().app.patch(json!({"audio": {"source": id}}));
            refresh_tray(h);
        }
        _ => match id.split_once(':') {
            Some(("to", l)) => drop(h.state::<Ctx>().app.patch(json!({"target_lang": l}))),
            Some(("profile", p)) => drop(h.state::<Ctx>().app.apply_profile(p)),
            _ => act(h, id),
        },
    }
}

// ---- tray ----

fn tray_icon(state: &str) -> Image<'static> {
    match state {
        "stopped" => tauri::include_image!("icons/tray-off.png"),
        "paused" => tauri::include_image!("icons/tray-paused.png"),
        "problem" => tauri::include_image!("icons/tray-problem.png"),
        _ => tauri::include_image!("icons/tray-on.png"),
    }
}

pub fn refresh_tray(h: &AppHandle) {
    let h2 = h.clone();
    let _ = h.run_on_main_thread(move || {
        if let Err(e) = draw_tray(&h2) {
            log::warn!("tray: {e}");
        }
    });
}

fn draw_tray(h: &AppHandle<Wry>) -> tauri::Result<()> {
    let (Some(tray), Some(c)) = (h.tray_by_id("tray"), h.try_state::<Ctx>()) else { return Ok(()) };
    let s = c.app.settings();
    let ru = russian(&s);
    let t = |r: &'static str, e: &'static str| if ru { r } else { e };
    let (running, paused) = (c.app.running(), c.app.paused());
    let src = c.capture.source.lock().unwrap().clone();
    let item = |id: &str, text: &str, key: &str| MenuItemBuilder::with_id(id, if key.is_empty() { text.to_string() } else { format!("{text}\t{key}") }).build(h);
    let check = |id: String, text: &str, on: bool| CheckMenuItemBuilder::with_id(id, text).checked(on).build(h);
    let k = &s.hotkeys;
    let sound = SubmenuBuilder::new(h, t("Источник звука", "Sound source")).item(&check("system".into(), t("Звук компьютера", "Computer sound"), s.audio.source == "system")?).item(&check("mic".into(), t("Микрофон", "Microphone"), s.audio.source == "mic")?).build()?;
    let mut to = SubmenuBuilder::new(h, t("Переводить на", "Translate into"));
    let mut shown = vec![];
    // the installed languages; all of them would not fit a menu
    for l in c.app.models.languages() {
        if l.code == s.target_lang || (l.state != "none" && l.code == l.base) {
            shown.push(check(format!("to:{}", l.code), if ru { &l.ru } else { &l.en }, l.code == s.target_lang)?);
        }
    }
    for i in &shown {
        to = to.item(i);
    }
    let mut profiles = SubmenuBuilder::new(h, t("Профиль", "Profile"));
    for p in c.app.profiles() {
        let name = match p.as_str() {
            "films" => t("Фильмы", "Films"),
            "games" => t("Игры", "Games"),
            "talk" => t("Общение", "Conversation"),
            other => other,
        };
        profiles = profiles.item(&MenuItemBuilder::with_id(format!("profile:{p}"), name).build(h)?);
    }
    let mut m = MenuBuilder::new(h).item(&item("toggle", if running { t("Остановить", "Stop") } else { t("Начать перевод", "Start translating") }, &k.toggle)?);
    if running {
        m = m.item(&item("pause", if paused { t("Продолжить", "Resume") } else { t("Приостановить", "Pause") }, &k.pause)?);
    }
    let m = m
        .separator()
        .item(&sound)
        .item(&to.build()?)
        .item(&profiles.build()?)
        .separator()
        .item(&item("overlay", if s.overlay.visible { t("Скрыть субтитры", "Hide subtitles") } else { t("Показать субтитры", "Show subtitles") }, &k.overlay)?)
        .item(&item("lock", if s.overlay.locked { t("Разблокировать окно субтитров", "Unlock the subtitle window") } else { t("Закрепить окно субтитров", "Lock the subtitle window") }, &k.lock)?)
        .separator()
        .item(&item("open", t("Открыть Audio Translator", "Open Audio Translator"), "")?)
        .item(&item("quit", t("Выйти", "Quit"), "")?)
        .build()?;
    tray.set_menu(Some(m))?;
    let state = match (running, paused, &src.problem) {
        (false, ..) => "stopped",
        (_, true, _) => "paused",
        (_, _, Some(_)) => "problem",
        _ => "on",
    };
    tray.set_icon(Some(tray_icon(state)))?;
    let from = if src.kind == "mic" { t("микрофон", "microphone") } else { t("звук компьютера", "computer sound") };
    let tip = match state {
        "stopped" => t("выключен", "off").to_string(),
        "paused" => t("пауза, звук не записывается", "paused, not listening").to_string(),
        "problem" => t("нет звука, откройте приложение", "no sound, open the app").to_string(),
        _ => format!("{} ({from})", t("слушает", "listening")),
    };
    tray.set_tooltip(Some(format!("Audio Translator: {tip}")))
}

// ---- hotkeys ----

static BOUND: Mutex<Vec<(u32, &'static str)>> = Mutex::new(vec![]);
static BOUND_FROM: Mutex<Option<Hotkeys>> = Mutex::new(None);

pub fn hotkeys() -> tauri::plugin::TauriPlugin<Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|h, key, e| {
            if e.state() == ShortcutState::Pressed {
                let what = BOUND.lock().unwrap().iter().find(|b| b.0 == key.id()).map(|b| b.1);
                if let Some(w) = what {
                    let h = h.clone();
                    std::thread::spawn(move || act(&h, w));
                }
            }
        })
        .build()
}

fn bind(h: &AppHandle, k: &Hotkeys) {
    {
        let mut from = BOUND_FROM.lock().unwrap();
        if from.as_ref() == Some(k) {
            return;
        }
        *from = Some(k.clone());
    }
    let g = h.global_shortcut();
    let _ = g.unregister_all();
    let mut bound = vec![];
    let mut bad = vec![];
    for (what, key) in [("toggle", &k.toggle), ("pause", &k.pause), ("overlay", &k.overlay), ("source", &k.source), ("swap", &k.swap), ("lock", &k.lock)] {
        if key.is_empty() {
            continue;
        }
        match key.parse::<tauri_plugin_global_shortcut::Shortcut>().map_err(|e| e.to_string()).and_then(|x| g.register(x).map(|_| x.id()).map_err(|e| e.to_string())) {
            Ok(id) => bound.push((id, what)),
            Err(e) => {
                log::warn!("hotkey {what} {key}: {e}");
                bad.push(what.to_string());
            }
        }
    }
    *BOUND.lock().unwrap() = bound;
    if let Some(c) = h.try_state::<Ctx>() {
        *c.bad_hotkeys.lock().unwrap() = bad.clone();
    }
    let _ = h.emit("core", json!({"type": "hotkeys", "bad": bad}));
}

// ---- updates ----

/// The new version's number, if there is one.
pub fn check_update(h: &AppHandle, asked: bool) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let u = h.updater().map_err(|e| e.to_string())?;
    let found = tauri::async_runtime::block_on(u.check()).map_err(|e| e.to_string())?.map(|u| u.version);
    log::info!("update check{}: {}", if asked { " (asked)" } else { "" }, found.as_deref().unwrap_or("nothing new"));
    *h.state::<Ctx>().update.lock().unwrap() = found.clone();
    let _ = h.emit("core", json!({"type": "update", "version": found}));
    Ok(found)
}

/// Downloads the new version, checks its signature and starts its installer, which reopens the app.
pub fn install_update(h: &AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    let u = h.updater().map_err(|e| e.to_string())?;
    let Some(u) = tauri::async_runtime::block_on(u.check()).map_err(|e| e.to_string())? else { return Ok(()) };
    log::info!("updating to {}", u.version);
    let (h2, mut got, mut shown) = (h.clone(), 0u64, 0u64);
    let r = tauri::async_runtime::block_on(u.download(
        move |n, total| {
            got += n as u64;
            let pct = total.map_or(0, |t| got * 100 / t.max(1));
            if pct != shown {
                shown = pct;
                let _ = h2.emit("core", json!({"type": "update_progress", "percent": pct}));
            }
        },
        || {},
    ));
    let r = r.and_then(|file| {
        log::info!("downloaded {} bytes, the signature is right", file.len());
        // a run with its own data folder must not change the installed app
        if std::env::args().any(|a| a == "--data") { Ok(()) } else { u.install(file) }
    });
    r.map_err(|e| {
        log::error!("update: {e}");
        e.to_string()
    })?;
    if std::env::args().any(|a| a == "--data") {
        return Ok(());
    }
    h.restart()
}
