//! Elgato's Stream Deck app and StarScreen can't both have the Galleon's deck. With "Use the deck" on
//! and the app running, StarScreen says so, closes it if that's all right, and opens it again on the
//! way out.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The app is open, or that hasn't been looked at yet: StarScreen leaves the deck alone.
pub static IN_THE_WAY: AtomicBool = AtomicBool::new(true);
static LEAVING: AtomicBool = AtomicBool::new(false);

const EXE: &str = "StreamDeck.exe";

/// Where the app StarScreen closed is, until it's open again. Kept in a file: StarScreen may be
/// started again (an update, a saved setting) before that.
fn note(dir: &Path) -> PathBuf {
    dir.join("stream_deck_closed.txt")
}

/// Opens the app again if StarScreen closed it. For when StarScreen quits; not when it restarts itself.
pub fn reopen(dir: &Path) {
    LEAVING.store(true, Ordering::SeqCst);
    open_again(dir);
}

fn open_again(dir: &Path) {
    let Ok(exe) = std::fs::read_to_string(note(dir)) else { return };
    let _ = std::fs::remove_file(note(dir));
    let exe = PathBuf::from(exe.trim());
    // (Only ever the app itself, whatever the file says.)
    if !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE)) || !exe.is_file() || os::running().is_some() {
        return;
    }
    // (As Windows starts it at sign-in: by the clock, without its window.)
    let r = std::process::Command::new(&exe).arg("--runinbk").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    match r {
        Ok(_) => tracing::info!("the Stream Deck app is open again"),
        Err(e) => tracing::warn!("couldn't open the Stream Deck app again: {e}"),
    }
}

/// What to do about the app now.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Step {
    Nothing,
    /// StarScreen doesn't use the deck (any more): the app can have it.
    GiveBack,
    Ask,
    /// Asked before, or not a good moment: the deck waits.
    Wait,
}

/// `first`: nothing has been asked since StarScreen started or the switch was turned on.
fn step(use_deck: bool, running: bool, declined: bool, first: bool, playing: bool) -> Step {
    match (use_deck, running) {
        (false, _) => Step::GiveBack,
        (true, false) => Step::Nothing,
        (true, true) if declined => Step::Wait,
        // (No window over the game for an app that was opened in the middle of it.)
        (true, true) if playing && !first => Step::Wait,
        (true, true) => Step::Ask,
    }
}

/// Watches for the app for as long as StarScreen runs.
pub fn watch(dir: PathBuf, use_deck: impl Fn() -> bool, playing: impl Fn() -> bool) {
    let (mut declined, mut first) = (false, true);
    while !LEAVING.load(Ordering::SeqCst) {
        let on = use_deck();
        let app = if on { os::running() } else { None };
        if app.is_none() {
            declined = false;
        }
        match step(on, app.is_some(), declined, first, playing()) {
            Step::GiveBack => {
                IN_THE_WAY.store(false, Ordering::SeqCst);
                first = true;
                open_again(&dir);
            }
            Step::Nothing => {
                IN_THE_WAY.store(false, Ordering::SeqCst);
                first = false;
            }
            Step::Wait => IN_THE_WAY.store(true, Ordering::SeqCst),
            Step::Ask => {
                IN_THE_WAY.store(true, Ordering::SeqCst);
                let here = galleon::usb::parts().is_ok_and(|p| p.iter().any(|x| x.0 == galleon::proto::DECK));
                // (Without the keyboard there's nothing to close it for. It may be plugged in later.)
                if here {
                    first = false;
                    let russian = crate::app::load_settings().ui_lang == "ru";
                    if os::ask(text(russian, false)) {
                        let exe = app.expect("running");
                        // (Written first: should StarScreen die in between, it's still known.)
                        let _ = std::fs::write(note(&dir), exe.to_string_lossy().as_bytes());
                        if os::close() {
                            tracing::info!("closed the Stream Deck app; it opens again when StarScreen quits");
                            IN_THE_WAY.store(false, Ordering::SeqCst);
                        } else {
                            tracing::warn!("the Stream Deck app couldn't be closed");
                            let _ = std::fs::remove_file(note(&dir));
                            declined = true;
                            os::tell(text(russian, true));
                        }
                    } else {
                        declined = true;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn text(russian: bool, failed: bool) -> &'static str {
    match (russian, failed) {
        (false, false) => "The Stream Deck app is open. It has to close so StarScreen can use your Galleon's deck.\n\nStarScreen will close it now, and open it again when you quit StarScreen.\n\nCancel leaves it open, and StarScreen won't use the deck until you close it.",
        (false, true) => "StarScreen couldn't close the Stream Deck app. Right-click its icon by the clock and quit it there, and StarScreen will take the deck.",
        (true, false) => "Открыто приложение Stream Deck. Его нужно закрыть, чтобы StarScreen мог использовать панель вашего Galleon.\n\nStarScreen закроет его сейчас и снова откроет, когда вы выйдете из StarScreen.\n\n«Отмена» оставит его открытым, и StarScreen не займёт панель, пока вы его не закроете.",
        (true, true) => "Не удалось закрыть приложение Stream Deck. Щёлкните правой кнопкой мыши его значок рядом с часами и выйдите из него, тогда StarScreen займёт панель.",
    }
}

#[cfg(windows)]
mod os {
    use super::EXE;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, MessageBoxW, PostMessageW, IDOK, MB_ICONINFORMATION, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND, MB_TOPMOST, WM_CLOSE,
    };

    fn pids() -> Vec<u32> {
        let mut out = vec![];
        // SAFETY: the entry's size is set as Windows asks, and the handle closed.
        unsafe {
            let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if h == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(h, &mut e);
            while more != 0 {
                let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(EXE) {
                    out.push(e.th32ProcessID);
                }
                more = Process32NextW(h, &mut e);
            }
            CloseHandle(h);
        }
        out
    }

    fn path_of(pid: u32) -> Option<PathBuf> {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        // SAFETY: the length is the buffer's, and the handle closed.
        let ok = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n);
            CloseHandle(h);
            ok
        };
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&b[..n as usize])))
    }

    /// Where the app runs from, if it does.
    pub fn running() -> Option<PathBuf> {
        let p = pids();
        p.iter().find_map(|p| path_of(*p)).or_else(|| (!p.is_empty()).then(PathBuf::new))
    }

    unsafe extern "system" fn close_window(w: HWND, all: LPARAM) -> i32 {
        let all = unsafe { &*(all as *const Vec<u32>) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        if all.contains(&pid) && unsafe { IsWindowVisible(w) } != 0 {
            unsafe { PostMessageW(w, WM_CLOSE, 0, 0) };
        }
        1
    }

    fn gone_within(ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while !pids().is_empty() {
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    /// Its window first, for anything being edited there; then the app, which otherwise stays by the clock.
    pub fn close() -> bool {
        let all = pids();
        // SAFETY: the list outlives the call, which comes back when every window has been looked at.
        unsafe { EnumWindows(Some(close_window), &all as *const Vec<u32> as LPARAM) };
        if gone_within(2500) {
            return true;
        }
        for p in pids() {
            // SAFETY: a process with the app's own name, and the handle closed.
            unsafe {
                let h = OpenProcess(PROCESS_TERMINATE, 0, p);
                if !h.is_null() {
                    TerminateProcess(h, 0);
                    CloseHandle(h);
                }
            }
        }
        gone_within(3000)
    }

    fn show(t: &str, kind: u32) -> i32 {
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (t, title) = (w(t), w("StarScreen"));
        // SAFETY: both texts end in a zero and outlive the call.
        unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), title.as_ptr(), kind | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST) }
    }

    pub fn ask(t: &str) -> bool {
        show(t, MB_OKCANCEL) == IDOK
    }

    pub fn tell(t: &str) {
        show(t, MB_OK);
    }

    #[cfg(test)]
    mod tests {
        /// A harmless program under the app's name: found, closed, and opened again from the note.
        #[test]
        fn closes_it_and_opens_it_again() {
            let dir = std::env::temp_dir().join(format!("ss-streamdeck-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("StreamDeck.exe");
            std::fs::copy(r"C:\Windows\System32\ping.exe", &exe).unwrap();
            let mut c = std::process::Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            let at = super::running().expect("it runs");
            assert!(at.to_string_lossy().eq_ignore_ascii_case(&exe.to_string_lossy()), "{at:?}");
            assert!(super::close());
            assert!(super::running().is_none());
            let _ = c.wait();
            std::fs::write(super::super::note(&dir), at.to_string_lossy().as_bytes()).unwrap();
            super::super::open_again(&dir);
            assert!(!super::super::note(&dir).exists());
        }
    }
}

#[cfg(not(windows))]
mod os {
    use std::path::PathBuf;
    pub fn running() -> Option<PathBuf> {
        None
    }
    pub fn close() -> bool {
        true
    }
    pub fn ask(_: &str) -> bool {
        false
    }
    pub fn tell(_: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_it_asks() {
        // At the start, even with the game running already.
        assert_eq!(step(true, true, false, true, true), Step::Ask);
        // Opened later: asked between flights, not over the game.
        assert_eq!(step(true, true, false, false, false), Step::Ask);
        assert_eq!(step(true, true, false, false, true), Step::Wait);
        // Asked once.
        assert_eq!(step(true, true, true, false, false), Step::Wait);
        assert_eq!(step(true, false, false, true, false), Step::Nothing);
        // The deck isn't used: never a word, and the app comes back if it was closed for it.
        assert_eq!(step(false, true, false, true, false), Step::GiveBack);
    }

    #[test]
    fn opens_nothing_but_the_app() {
        let dir = std::env::temp_dir().join(format!("ss-sd-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let other = dir.join("other.exe");
        std::fs::write(&other, "x").unwrap();
        std::fs::write(note(&dir), other.to_string_lossy().as_bytes()).unwrap();
        open_again(&dir);
        assert!(!note(&dir).exists());
        open_again(&dir);
    }
}
