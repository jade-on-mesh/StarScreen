//! StarScreen-Galleon-Test.exe: tries everything StarScreen 3.0 wants from a Galleon 100 SD, asks what
//! was seen, and writes a report. It changes nothing on the keyboard that unplugging it wouldn't undo.

use std::fmt::Write;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use galleon::trial::{self, Person};
use galleon::{proto, usb};

static LEAVING: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);

struct Console(mpsc::Receiver<String>);

impl Person for Console {
    fn say(&mut self, l: &str) {
        println!("{l}");
    }
    fn heard(&mut self) -> Option<String> {
        self.0.try_recv().ok()
    }
    fn leaving(&mut self) -> bool {
        LEAVING.load(Ordering::SeqCst)
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};

    /// Ctrl+C or the window's X: Windows waits up to five seconds for this to return.
    unsafe extern "system" fn closing(_: u32) -> BOOL {
        LEAVING.store(true, Ordering::SeqCst);
        for _ in 0..45 {
            if DONE.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        1
    }

    pub fn watch_for_closing() {
        // SAFETY: a plain function that lives as long as the program.
        unsafe { SetConsoleCtrlHandler(Some(closing), 1) };
    }

    /// Which programs that also talk to the keyboard are running.
    pub fn others() -> Vec<String> {
        let mut v = vec![];
        // SAFETY: the entry's size is set as Windows asks, and the handle closed.
        unsafe {
            let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if h == INVALID_HANDLE_VALUE {
                return v;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(h, &mut e);
            while more != 0 {
                let n = e.szExeFile.iter().take_while(|c| **c != 0).copied().collect::<Vec<_>>();
                let n = String::from_utf16_lossy(&n);
                let l = n.to_ascii_lowercase();
                if ["streamdeck.exe", "icue.exe", "openrgb.exe", "signalrgb.exe", "galleond.exe"].contains(&l.as_str()) && !v.contains(&n) {
                    v.push(n);
                }
                more = Process32NextW(h, &mut e);
            }
            CloseHandle(h);
        }
        v
    }
}
#[cfg(not(windows))]
mod win {
    pub fn watch_for_closing() {}
    pub fn others() -> Vec<String> {
        vec![]
    }
}

fn main() {
    win::watch_for_closing();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    println!("StarScreen: Corsair Galleon 100 SD test, version {}\n", env!("CARGO_PKG_VERSION"));
    // "all" after its name: the first round again, lights and all.
    let all = std::env::args().any(|a| a == "all");
    println!("Round two: the lights around the dials, and how fast the deck takes pictures. About four minutes.");
    println!("It never opens the part of the keyboard that carries typing, and saves nothing on the keyboard.");
    println!("If anything looks stuck afterwards, unplug the keyboard and plug it back in.\n");

    let mut report = format!("StarScreen Galleon test {}, round two\n", env!("CARGO_PKG_VERSION"));
    let others = win::others();
    let _ = writeln!(report, "Also running: {}", if others.is_empty() { "nothing that uses the keyboard".into() } else { others.join(", ") });
    if !others.is_empty() {
        println!("Also running: {}. Leave it for this first run, so we learn whether they get along.", others.join(", "));
    }
    match usb::parts() {
        Ok(p) => {
            let mut lines: Vec<String> = p.iter().map(|(id, i, page, usage)| format!("{id:04x} interface {i} page {page:04x} usage {usage:04x}")).collect();
            lines.sort();
            lines.dedup();
            let _ = writeln!(report, "Parts:\n  {}", lines.join("\n  "));
            if !p.iter().any(|x| x.0 == proto::DECK || x.0 == proto::KEYBOARD) {
                println!("No Galleon 100 SD found. Check that both of its USB plugs are in, then start this again.");
            }
        }
        Err(e) => println!("{e}"),
    }
    println!("Press Enter to start.");
    while rx.try_recv().is_err() {
        if LEAVING.load(Ordering::SeqCst) {
            DONE.store(true, Ordering::SeqCst);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    println!("Starting...");
    let mut who = Console(rx);
    report += &if all { trial::run(&mut who, usb::deck(), usb::lights) } else { trial::second(&mut who, usb::deck) };
    let to = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("galleon-report-2.txt"))).unwrap_or_else(|| "galleon-report-2.txt".into());
    println!("\n---------------- Report ----------------\n{report}----------------------------------------");
    match std::fs::write(&to, report.replace('\n', "\r\n")) {
        Ok(()) => println!("\nSaved as {}. Send that file to Claude.", to.display()),
        Err(e) => println!("\nIt couldn't be saved ({e}): copy the text above instead."),
    }
    DONE.store(true, Ordering::SeqCst);
    if !LEAVING.load(Ordering::SeqCst) {
        println!("Everything has been given back to the keyboard. Press Enter to close.");
        while who.heard().is_none() && !who.leaving() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
