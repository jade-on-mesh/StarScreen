//! Positions from the game's /showlocation chat command: the game copies
//! "Coordinates: x:… y:… z:…" to the clipboard, and the bridge picks it up.
//!
//! Only that text is read from the clipboard; anything else on it is ignored and never logged.
//! The Locate button can send /showlocation in the game's chat for you (one press, one command, the
//! same keys you'd press yourself); it never runs on its own. The command is pasted, not typed: with
//! the chat window hidden, Enter opens nothing and typed letters would work the ship (N the gear, I
//! the thrusters). When no position comes back, the chat window was likely hidden: it's opened with
//! its key for a second try, and hidden again.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fix {
    /// Metres, in the star system's frame.
    pub pos: [f64; 3],
    /// Unix seconds when it was copied.
    pub at: f64,
    pub seq: u64,
}

/// x, y and z (metres) from the clipboard text, if it's a /showlocation result.
pub fn parse(text: &str) -> Option<[f64; 3]> {
    if text.len() > 600 || !text.to_ascii_lowercase().contains("coordinates") {
        return None;
    }
    let mut out = [0.0; 3];
    for (i, axis) in ['x', 'y', 'z'].iter().enumerate() {
        let lower = text.to_ascii_lowercase();
        let mut found = None;
        let bytes = lower.as_bytes();
        for (k, _) in lower.match_indices(*axis) {
            // The axis letter as its own word, then ':' or '='.
            if k > 0 && bytes[k - 1].is_ascii_alphanumeric() {
                continue;
            }
            let rest = lower[k + 1..].trim_start();
            let Some(rest) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('=')) else { continue };
            let rest = rest.trim_start();
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | ',' | '+' | 'e' | 'E')).filter(|c| *c != ',').collect();
            if let Ok(v) = n.parse::<f64>() {
                found = Some(v);
                break;
            }
        }
        out[i] = found?;
    }
    if out.iter().all(|v| v.is_finite()) {
        Some(out)
    } else {
        None
    }
}

pub fn now_unix() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// 0 not available here, 1 ready, 2 at it, 3 the last try came to nothing (for a few seconds).
pub static LOCATE: AtomicU8 = AtomicU8::new(0);
/// How many positions have come in.
static SEEN: AtomicU64 = AtomicU64::new(0);
/// How long the game gets to answer.
const ANSWER_MS: u64 = 2500;

/// The last position read and when, so one still on the clipboard when StarScreen starts isn't
/// taken for where you are now.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    pos: [f64; 3],
    at: f64,
}
fn kept_file() -> std::path::PathBuf {
    crate::paths::data_dir().join("nav").join("last_fix.json")
}

/// When a position found on the clipboard at the start was read: only known when it's the last one
/// StarScreen read itself.
fn age_of(pos: [f64; 3], kept: Option<&Kept>) -> Option<f64> {
    kept.filter(|k| k.pos.iter().zip(pos).all(|(a, b)| (a - b).abs() < 0.01)).map(|k| k.at)
}

/// Starts watching the clipboard; the newest position lands in the returned slot.
/// (The app restarts the bridge in the same process: one watcher serves them all.)
pub fn start() -> Arc<Mutex<Option<Fix>>> {
    static SLOT: std::sync::OnceLock<Arc<Mutex<Option<Fix>>>> = std::sync::OnceLock::new();
    if cfg!(windows) || which("xdotool") {
        LOCATE.store(1, Ordering::Relaxed);
    }
    SLOT.get_or_init(|| {
        let slot = Arc::new(Mutex::new(None));
        watch(Arc::clone(&slot));
        slot
    })
    .clone()
}

fn watch(out: Arc<Mutex<Option<Fix>>>) {
    std::thread::spawn(move || {
        let mut last_mark: Option<u64> = None;
        let mut last_text = String::new();
        let mut seq = 0u64;
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let Some((mark, text)) = clip::read(last_mark) else { continue };
            let first = last_mark.is_none();
            last_mark = Some(mark);
            // (Windows counts every copy: the same position again is a new one, from the same spot.)
            if text == last_text && !cfg!(windows) {
                continue;
            }
            last_text = text;
            if let Some(pos) = parse(&last_text) {
                let at = if first {
                    let kept = std::fs::read(kept_file()).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok());
                    let Some(at) = age_of(pos, kept.as_ref()) else {
                        tracing::info!("a position was on the clipboard already, from who knows when: not taken");
                        continue;
                    };
                    tracing::info!("position kept from {:.0} min ago", (now_unix() - at) / 60.0);
                    at
                } else {
                    tracing::info!("position from /showlocation");
                    let at = now_unix();
                    let _ = std::fs::create_dir_all(kept_file().parent().expect("nav folder"));
                    let _ = std::fs::write(kept_file(), serde_json::to_vec(&Kept { pos, at }).unwrap_or_default());
                    at
                };
                seq += 1;
                *out.lock().expect("fix") = Some(Fix { pos, at, seq });
                SEEN.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
}

fn which(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

/// The chat command for an emote's action ("emote_dance": "/dance"). Combat signals have none.
pub fn emote_command(action: &str) -> Option<&'static str> {
    const ALL: [&str; 34] = [
        "/agree", "/angry", "/atease", "/attention", "/blah", "/bored", "/bow", "/burp", "/cheer", "/chicken", "/clap", "/come", "/cry", "/dance", "/disagree", "/failure", "/flex", "/flirt", "/gasp",
        "/gloat", "/greet", "/laugh", "/launch", "/point", "/rude", "/salute", "/sit", "/sleep", "/smell", "/taunt", "/threaten", "/wait", "/wave", "/whistle",
    ];
    let e = action.strip_prefix("emote_")?;
    ALL.into_iter().find(|c| &c[1..] == e)
}

/// Free for another command: takes it if so.
fn take() -> bool {
    [1, 3].into_iter().any(|was| LOCATE.compare_exchange(was, 2, Ordering::Relaxed, Ordering::Relaxed).is_ok())
}

/// Sends a chat command in the game, one at a time. False when that can't be done here, or one
/// is on its way already.
pub fn type_command(cmd: &'static str) -> bool {
    if !take() {
        return false;
    }
    std::thread::spawn(move || {
        if let Err(e) = keys::send_chat(cmd, None) {
            tracing::warn!("couldn't send {cmd}: {e:#}");
        }
        std::thread::sleep(Duration::from_millis(400));
        LOCATE.store(1, Ordering::Relaxed);
    });
    true
}

/// Sends /showlocation in the game and waits for the position; says so when none comes back.
pub fn locate() {
    if !take() {
        return;
    }
    std::thread::spawn(|| {
        let before = SEEN.load(Ordering::Relaxed);
        let answered = || {
            let until = std::time::Instant::now() + Duration::from_millis(ANSWER_MS);
            while std::time::Instant::now() < until {
                if SEEN.load(Ordering::Relaxed) != before {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        let why = match keys::send_chat("/showlocation", Some(&answered)) {
            Ok(true) => None,
            Ok(false) => Some("No position came back. Open the game's chat with F12, then try Locate again."),
            Err(e) => {
                tracing::warn!("couldn't send /showlocation: {e:#}");
                Some("I can't reach the game to ask where we are. Click on the game, then try Locate again.")
            }
        };
        if let Some(why) = why {
            tracing::warn!("locate: {why}");
            *crate::voice::SAY_LATER.lock().expect("say later") = Some(why.to_owned());
            LOCATE.store(3, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(4));
            // (Unless another try has begun.)
            let _ = LOCATE.compare_exchange(3, 1, Ordering::Relaxed, Ordering::Relaxed);
        } else {
            LOCATE.store(1, Ordering::Relaxed);
        }
    });
}

#[cfg(windows)]
mod clip {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;

    /// Puts text on the clipboard. False when it stays busy.
    pub fn set(text: &str) -> bool {
        let w: Vec<u16> = text.encode_utf16().chain([0]).collect();
        for _ in 0..8 {
            unsafe {
                if OpenClipboard(std::ptr::null_mut()) != 0 {
                    EmptyClipboard();
                    let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
                    let mut ok = false;
                    if !h.is_null() {
                        let p = GlobalLock(h) as *mut u16;
                        if !p.is_null() {
                            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                            GlobalUnlock(h);
                            // (Windows owns it from here.)
                            ok = !SetClipboardData(CF_UNICODETEXT, h).is_null();
                        }
                    }
                    CloseClipboard();
                    if ok {
                        return true;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        false
    }

    /// The clipboard's text when it changed since `last` (Windows counts every change).
    pub fn read(last: Option<u64>) -> Option<(u64, String)> {
        unsafe {
            let n = GetClipboardSequenceNumber() as u64;
            if Some(n) == last {
                return None;
            }
            if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
                return Some((n, String::new()));
            }
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None; // busy: try again next time
            }
            let mut text = String::new();
            let h: HANDLE = GetClipboardData(CF_UNICODETEXT);
            if !h.is_null() {
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let max = (GlobalSize(h) / 2).min(2048);
                    let mut len = 0;
                    while len < max && *p.add(len) != 0 {
                        len += 1;
                    }
                    text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            Some((n, text))
        }
    }
}

#[cfg(not(windows))]
mod clip {
    use std::process::Command;

    /// The clipboard's text (through wl-paste or xclip; the game runs under Wine or Proton).
    pub fn read(last: Option<u64>) -> Option<(u64, String)> {
        let tries: [(&str, &[&str]); 3] = [("wl-paste", &["-n", "-t", "text"]), ("xclip", &["-selection", "clipboard", "-o"]), ("xsel", &["-b", "-o"])];
        for (cmd, args) in tries {
            if let Ok(o) = Command::new(cmd).args(args).output() {
                if o.status.success() {
                    let t = String::from_utf8_lossy(&o.stdout[..o.stdout.len().min(2048)]).into_owned();
                    let mark = last.unwrap_or(0) + 1;
                    return Some((mark, t));
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        None
    }
}

#[cfg(windows)]
mod keys {
    use anyhow::{bail, Result};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

    const PRESS_MS: u32 = 60;

    fn wait(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn press(game: HWND, vks: &[i32]) -> Result<()> {
        // Looked at before every key: nothing goes into whatever else you've switched to.
        if !crate::gamewin::in_front(game) {
            bail!("the game isn't the window in front any more");
        }
        crate::keybinds::tap_keys(vks, PRESS_MS);
        Ok(())
    }

    /// Enter, the command pasted, Enter.
    fn once(game: HWND) -> Result<()> {
        const ENTER: i32 = 0x0D;
        press(game, &[ENTER])?;
        wait(600);
        press(game, &[0xA2, 0x56])?;
        wait(300);
        press(game, &[ENTER])
    }

    /// Sends a command in the game's chat, and gives the focus back. With `answered` (true once the
    /// game has), it's tried again with the chat window opened; false: no answer then either.
    pub fn send_chat(cmd: &str, answered: Option<&dyn Fn() -> bool>) -> Result<bool> {
        let Some(game) = crate::gamewin::find() else { bail!("the game's window isn't open") };
        let before = unsafe { GetForegroundWindow() };
        let was_front = crate::gamewin::in_front(game);
        if !crate::gamewin::to_front(game) {
            bail!("the game isn't the window in front");
        }
        if !was_front {
            wait(150);
        }
        let had = super::clip::read(None).map(|t| t.1).unwrap_or_default();
        if !super::clip::set(cmd) {
            bail!("the clipboard is busy");
        }
        let r = (|| {
            once(game)?;
            let Some(answered) = answered else {
                // Nothing to wait for: what you had copied goes back.
                wait(300);
                if !had.is_empty() {
                    super::clip::set(&had);
                }
                return Ok(true);
            };
            if answered() {
                return Ok(true);
            }
            // The chat window hidden, most likely: shown for this, then hidden again.
            let Some(chat) = crate::keybinds::codes("toggle_chat", "f12") else { return Ok(false) };
            tracing::info!("locate: no answer; trying again with the chat window opened");
            press(game, &chat)?;
            wait(600);
            super::clip::set(cmd);
            let sent = once(game);
            let ok = sent.is_ok() && answered();
            wait(200);
            press(game, &chat)?;
            sent?;
            Ok(ok)
        })();
        if !was_front && !before.is_null() {
            wait(200);
            unsafe { SetForegroundWindow(before) };
        }
        r
    }
}

#[cfg(not(windows))]
mod keys {
    use anyhow::{bail, Result};
    use std::process::Command;

    pub fn send_chat(cmd: &str, answered: Option<&dyn Fn() -> bool>) -> Result<bool> {
        let ok = Command::new("xdotool")
            .args(["search", "--name", "^Star Citizen", "windowactivate", "--sync", "key", "Return", "sleep", "0.6", "type", "--delay", "25", cmd])
            .status()?
            .success()
            && Command::new("xdotool").args(["key", "Return"]).status()?.success();
        if !ok {
            bail!("xdotool couldn't find the game's window");
        }
        Ok(answered.is_none_or(|a| a()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emotes_have_their_command() {
        assert_eq!(emote_command("emote_atease"), Some("/atease"));
        assert_eq!(emote_command("emote_cs_left"), None);
        assert_eq!(emote_command("v_eject"), None);
        // Every one on the panels' sheet.
        let ui = include_str!("../../firmware/lib/vmfd_core/src/vmfd_ui_pages.c");
        let list = ui.split("EMOTES[] = {").nth(1).unwrap().split('}').next().unwrap();
        for e in list.split(',').map(|x| x.trim().trim_matches('"')).filter(|x| !x.is_empty()) {
            assert!(emote_command(&format!("emote_{e}")).is_some(), "{e}");
        }
    }

    #[test]
    fn an_old_position_isnt_where_you_are_now() {
        let k = Kept { pos: [1.0, 2.0, 3.0], at: 500.0 };
        assert_eq!(age_of([1.0, 2.0, 3.0], Some(&k)), Some(500.0));
        assert_eq!(age_of([1.0, 2.0, 9.0], Some(&k)), None);
        assert_eq!(age_of([1.0, 2.0, 3.0], None), None);
    }

    #[test]
    fn reads_showlocation() {
        let p = parse("Coordinates: x:-18930539540.392 y:-2610158765.392 z:0.0").unwrap();
        assert_eq!(p, [-18930539540.392, -2610158765.392, 0.0]);
        // Other layouts seen over the patches: commas in numbers, '=', other order, a line before.
        let p = parse("Location\nCoordinates: z = 12.5, x = 1,234.5, y=-3").unwrap();
        assert_eq!(p, [1234.5, -3.0, 12.5]);
        assert!(parse("just some text with x: 1 y: 2 z: 3").is_none());
        assert!(parse("Coordinates: x:1 y:2").is_none());
    }
}
