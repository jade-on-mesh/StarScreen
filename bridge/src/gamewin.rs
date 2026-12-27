//! The game's window, for the keys that have to be pressed in it.
//!
//! It's told by its process (StarCitizen.exe), not by its title: another window can be called "Star
//! Citizen" too (a folder, a launcher, a mirror of the headset), and then the game right in front of
//! you was taken for something else.

/// A window on the screen, as far as telling them apart goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub id: isize,
    pub pid: u32,
    pub title: String,
    /// Width × height.
    pub area: i64,
}

/// The game's window among the visible ones: of its process, the one with its title, else the
/// biggest. Without the process (it can't be seen on some setups), by the title alone.
pub fn pick(all: &[Win], game_pids: &[u32]) -> Option<isize> {
    let titled = |w: &&Win| w.title.trim_start().starts_with("Star Citizen");
    let own: Vec<&Win> = all.iter().filter(|w| game_pids.contains(&w.pid)).collect();
    if game_pids.is_empty() {
        return all.iter().filter(titled).max_by_key(|w| w.area).map(|w| w.id);
    }
    own.iter().copied().filter(titled).max_by_key(|w| w.area).or_else(|| own.iter().copied().max_by_key(|w| w.area)).map(|w| w.id)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::Win;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    fn pid_of(w: HWND) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        pid
    }

    fn title_of(w: HWND) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetWindowTextW(w, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    fn game_pids() -> Vec<u32> {
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snap, &mut e) != 0;
            while more {
                let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case("StarCitizen.exe") {
                    out.push(e.th32ProcessID);
                }
                more = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        out
    }

    unsafe extern "system" fn note(w: HWND, all: LPARAM) -> i32 {
        if unsafe { IsWindowVisible(w) } != 0 {
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            unsafe { GetWindowRect(w, &mut r) };
            let all = unsafe { &mut *(all as *mut Vec<Win>) };
            all.push(Win { id: w as isize, pid: pid_of(w), title: title_of(w), area: i64::from(r.right - r.left) * i64::from(r.bottom - r.top) });
        }
        1
    }

    /// The game's window, if it's running.
    pub fn find() -> Option<HWND> {
        let mut all: Vec<Win> = Vec::new();
        unsafe { EnumWindows(Some(note), &mut all as *mut Vec<Win> as LPARAM) };
        super::pick(&all, &game_pids()).map(|w| w as HWND)
    }

    /// Whether the game (any window of it) is what your keys go to.
    pub fn in_front(game: HWND) -> bool {
        let w = unsafe { GetForegroundWindow() };
        !w.is_null() && (w == game || pid_of(w) == pid_of(game))
    }

    /// Brings the game to the front if it isn't there. False: Windows wouldn't have it.
    pub fn to_front(game: HWND) -> bool {
        for _ in 0..3 {
            if in_front(game) {
                return true;
            }
            unsafe {
                if IsIconic(game) != 0 {
                    ShowWindow(game, SW_RESTORE);
                }
                // Windows lets only the program that had the last input change what's in front: an
                // empty mouse event (it moves nothing) counts as ours.
                let nothing = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: 0, time: 0, dwExtraInfo: 0 } } };
                SendInput(1, &nothing, std::mem::size_of::<INPUT>() as i32);
                SetForegroundWindow(game);
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        let front = in_front(game);
        if !front {
            tracing::warn!("the game wouldn't come to the front: \"{}\" stays there", title_of(unsafe { GetForegroundWindow() }));
        }
        front
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_is_told_by_its_process_not_its_title() {
        let w = |id, pid, title: &str, area| Win { id, pid, title: title.into(), area };
        let all = [w(1, 50, "Star Citizen", 900_000), w(2, 7, "", 100), w(3, 7, "Star Citizen ", 2_000_000), w(4, 7, "console", 9_000_000)];
        assert_eq!(pick(&all, &[7]), Some(3));
        assert_eq!(pick(&all[..2], &[7]), Some(2), "whatever it calls itself");
        assert_eq!(pick(&all[..1], &[7]), None, "a folder with its name isn't the game");
        assert_eq!(pick(&all, &[]), Some(3), "by the title when the process can't be seen");
    }
}
