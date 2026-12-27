//! The hit warning: a red frame around the game when you're hit, thicker and brighter when it
//! reaches the hull. Four thin windows of StarScreen's own, one along each edge of the game's
//! window, that fade out by themselves. They're only drawn over it: clicks go through them, they
//! never take the keyboard, and nothing touches the game. Off until switched on in the app. (The
//! game has to run windowed or borderless; full screen, Windows shows nothing over it.)

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::Value;

pub static ON: AtomicBool = AtomicBool::new(false);

fn file(dir: &Path) -> std::path::PathBuf {
    dir.join("hitframe.json")
}

pub fn load(dir: &Path) {
    let on = std::fs::read(file(dir)).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|j| j["on"].as_bool() == Some(true));
    ON.store(on, Ordering::Relaxed);
}

pub fn set(dir: &Path, on: bool) {
    ON.store(on, Ordering::Relaxed);
    let _ = std::fs::write(file(dir), serde_json::json!({"on": on}).to_string());
}

/// Tells a hit from the readings: None, or how bad (1 the shields took it, 2 the hull).
#[derive(Default)]
pub struct Watch {
    seq: Option<i32>,
    hull: Option<f32>,
    ship: String,
}

impl Watch {
    pub fn tick(&mut self, s: &Snapshot) -> Option<u8> {
        let f = |k| match s.get(k) {
            Value::F32(v) if v.is_finite() => Some(*v),
            _ => None,
        };
        let seq = match s.get(id::HIT_SEQ) {
            Value::I32(v) => Some(*v),
            _ => None,
        };
        let ship = match s.get(id::VEH_NAME) {
            Value::Str(v) => v.clone(),
            _ => String::new(),
        };
        let hull = f(id::HULL);
        // Another ship has its own hull: nothing hit you by your sitting down in it.
        let same = ship == self.ship && !ship.is_empty();
        let hurt = same && matches!((self.hull, hull), (Some(a), Some(b)) if a - b > 0.002);
        let hit = same && matches!((self.seq, seq), (Some(a), Some(b)) if a != b);
        let bare = f(id::SHIELD_LEVEL).is_some_and(|x| x < 0.02);
        (self.seq, self.hull, self.ship) = (seq, hull, ship);
        if hurt || (hit && bare) {
            Some(2)
        } else if hit {
            Some(1)
        } else {
            None
        }
    }
}

/// How thick (thousandths of the window's height) and how strong at first, and how long it takes to go.
#[cfg_attr(not(windows), allow(dead_code))]
fn look(level: u8) -> (i32, f32, f32) {
    if level >= 2 { (22, 0.85, 0.9) } else { (9, 0.6, 0.55) }
}

/// Shows the frame. `anywhere`: around the screen when the game isn't there (the app's Show me).
pub fn flash(level: u8, anywhere: bool) {
    #[cfg(windows)]
    win::flash(level, anywhere);
    #[cfg(not(windows))]
    let _ = (level, anywhere);
}

#[cfg(windows)]
mod win {
    use std::sync::{mpsc, OnceLock};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics, GetWindowRect, PeekMessageW, RegisterClassW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE,
        SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use crate::gamewin;

    static TX: OnceLock<mpsc::Sender<(u8, bool)>> = OnceLock::new();

    pub fn flash(level: u8, anywhere: bool) {
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let _ = std::thread::Builder::new().name("hit frame".into()).spawn(move || run(&rx));
            tx
        });
        let _ = tx.send((level, anywhere));
    }

    unsafe extern "system" fn wndproc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        DefWindowProcW(w, m, a, b)
    }

    fn where_to(anywhere: bool) -> Option<RECT> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        match gamewin::find() {
            Some(g) if anywhere || gamewin::in_front(g) => {
                unsafe { GetWindowRect(g, &mut r) };
                (r.right - r.left > 200 && r.bottom - r.top > 200).then_some(r)
            }
            _ if anywhere => Some(RECT { right: unsafe { GetSystemMetrics(SM_CXSCREEN) }, bottom: unsafe { GetSystemMetrics(SM_CYSCREEN) }, ..r }),
            _ => None,
        }
    }

    fn run(rx: &mpsc::Receiver<(u8, bool)>) {
        let class: Vec<u16> = "StarScreenHitFrame\0".encode_utf16().collect();
        let edges: Vec<HWND> = unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = inst;
            wc.lpszClassName = class.as_ptr();
            wc.hbrBackground = CreateSolidBrush(0x0020_18FF); // 0x00BBGGRR: a warning red
            RegisterClassW(&wc);
            (0..4)
                .map(|_| {
                    CreateWindowExW(
                        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        class.as_ptr(),
                        std::ptr::null(),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        inst,
                        std::ptr::null(),
                    )
                })
                .collect()
        };
        if edges.iter().any(|w| w.is_null()) {
            tracing::warn!("hit warning: Windows wouldn't make its frame");
            return;
        }
        // (level, since): what's showing.
        let mut on: Option<(u8, Instant)> = None;
        loop {
            let next = if on.is_some() {
                rx.try_recv().ok()
            } else {
                match rx.recv_timeout(Duration::from_millis(400)) {
                    Ok(x) => Some(x),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            };
            if let Some((level, anywhere)) = next {
                // A lighter hit while a heavy one shows keeps the heavy look.
                let level = level.max(on.filter(|o| o.1.elapsed().as_secs_f32() < 0.4).map_or(0, |o| o.0));
                if let Some(r) = where_to(anywhere) {
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    let t = (super::look(level).0 * h / 1000).max(4);
                    let at = [(r.left, r.top, w, t), (r.left, r.bottom - t, w, t), (r.left, r.top + t, t, h - 2 * t), (r.right - t, r.top + t, t, h - 2 * t)];
                    for (e, (x, y, w, h)) in edges.iter().zip(at) {
                        unsafe {
                            SetLayeredWindowAttributes(*e, 0, (super::look(level).1 * 255.0) as u8, LWA_ALPHA);
                            SetWindowPos(*e, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                        }
                    }
                    on = Some((level, Instant::now()));
                }
            }
            if let Some((level, since)) = on {
                let (_, strong, secs) = super::look(level);
                let left = 1.0 - since.elapsed().as_secs_f32() / secs;
                for e in &edges {
                    unsafe {
                        if left <= 0.0 {
                            ShowWindow(*e, SW_HIDE);
                        } else {
                            SetLayeredWindowAttributes(*e, 0, (strong * left * 255.0) as u8, LWA_ALPHA);
                        }
                    }
                }
                if left <= 0.0 {
                    on = None;
                }
                std::thread::sleep(Duration::from_millis(16));
            }
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&m);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shields_or_hull() {
        let mut w = Watch::default();
        let snap = |ship: &str, seq: i32, hull: f32, sh: f32| {
            let mut s = Snapshot::empty();
            s.put(id::VEH_NAME, Value::Str(ship.into()));
            s.put(id::HIT_SEQ, Value::I32(seq));
            s.put(id::HULL, Value::F32(hull));
            s.put(id::SHIELD_LEVEL, Value::F32(sh));
            s
        };
        assert_eq!(w.tick(&snap("Gladius", 4, 1.0, 1.0)), None, "the first reading isn't a hit");
        assert_eq!(w.tick(&snap("Gladius", 5, 1.0, 0.8)), Some(1));
        assert_eq!(w.tick(&snap("Gladius", 5, 1.0, 0.8)), None);
        assert_eq!(w.tick(&snap("Gladius", 6, 0.9, 0.0)), Some(2));
        assert_eq!(w.tick(&snap("Gladius", 7, 0.9, 0.0)), Some(2), "no shields left to take it");
        assert_eq!(w.tick(&snap("Arrow", 9, 0.4, 1.0)), None, "another ship");
        assert_eq!(w.tick(&Snapshot::empty()), None);
        assert!(look(2).0 > look(1).0 && look(2).1 > look(1).1);
    }
}
