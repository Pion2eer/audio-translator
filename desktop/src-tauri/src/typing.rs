//! Types text into whatever field has the keyboard, in any program, the way an on-screen keyboard does.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Where and when something was last dictated: the next piece begins with a space there.
static LAST: Mutex<Option<(isize, Instant)>> = Mutex::new(None);

/// `false`: Windows didn't let it through.
pub fn enter(text: &str) -> bool {
    let window = unsafe { GetForegroundWindow() }.0 as isize;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let goes_on = last.is_some_and(|(w, at)| w == window && at.elapsed() < Duration::from_secs(60));
    let text = if goes_on { format!(" {text}") } else { text.to_string() };
    let key = |unit: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: unit, dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE }, time: 0, dwExtraInfo: 0 } },
    };
    let keys: Vec<INPUT> = text.encode_utf16().flat_map(|u| [key(u, false), key(u, true)]).collect();
    for part in keys.chunks(64) {
        // SAFETY: a filled array and the size of its elements
        if unsafe { SendInput(part, size_of::<INPUT>() as i32) } as usize != part.len() {
            return false;
        }
        // slow programs lose keys that come all at once
        std::thread::sleep(Duration::from_millis(5));
    }
    *last = Some((window, Instant::now()));
    true
}

#[cfg(test)]
mod tests {
    /// Types for real into the window in front: only by hand, `cargo test -- --ignored types`.
    #[test]
    #[ignore]
    fn types_into_the_active_field() {
        assert!(super::enter("Привет, это диктовка. «Ёж» & 😀"));
        assert!(super::enter("Second."));
    }
}
