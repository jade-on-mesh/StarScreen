//! The server on a Windows PC: a double-click asks what to do; set up, it starts with the PC, before
//! anybody signs in, as a task that runs under Windows' least account for services.

use std::io::{BufRead, Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TASK: &str = "StarScreen Friends Server";
const EXE: &str = "StarScreen-Friends-Server.exe";
type Res<T> = Result<T, String>;

fn env(k: &str, or: &str) -> PathBuf {
    std::env::var_os(k).map_or_else(|| or.into(), PathBuf::from)
}
/// Where it goes when it's set up: a folder only administrators can change.
fn home() -> PathBuf {
    env("ProgramFiles", r"C:\Program Files").join("StarScreen Friends Server")
}
fn kept() -> PathBuf {
    env("ProgramData", r"C:\ProgramData").join("StarScreen Friends Server")
}
/// Where places are kept when it only runs in its window.
pub fn own_folder() -> PathBuf {
    env("LOCALAPPDATA", ".").join("StarScreen Friends Server")
}
/// Windows' own programs by their whole path: never one of that name lying beside us.
fn system(name: &str) -> Command {
    Command::new(env("SystemRoot", r"C:\Windows").join("System32").join(name))
}

fn run(c: &mut Command, what: &str) -> Res<()> {
    let o = c.stdin(Stdio::null()).output().map_err(|e| format!("{what}: {e}"))?;
    if o.status.success() {
        return Ok(());
    }
    let t = [o.stderr, o.stdout].concat();
    Err(format!("{what}: {}", String::from_utf8_lossy(&t).trim()))
}

/// Whether a friends server answers on this PC.
pub fn answers() -> bool {
    let ask = || -> std::io::Result<bool> {
        let mut c = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], friends::PORT)), Duration::from_secs(1))?;
        c.set_read_timeout(Some(Duration::from_secs(2)))?;
        c.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")?;
        let mut t = String::new();
        c.take(4096).read_to_string(&mut t)?;
        Ok(t.contains("StarScreen friends server"))
    };
    ask().unwrap_or(false)
}

/// This PC's address at home. (Connecting a UDP socket sends nothing.)
fn address() -> String {
    let ip = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()));
    ip.map_or_else(|_| "this PC's address".into(), |a| a.ip().to_string())
}

pub fn where_it_is() {
    println!("  At home, your group's server is:  {}", address());
    println!("  For friends anywhere else, see:   https://github.com/jade-on-mesh/StarScreen/blob/main/docs/FRIENDS_SERVER.md");
}

fn installed() -> bool {
    home().join(EXE).is_file()
}
fn admin() -> bool {
    // (Only an administrator may ask this.)
    run(&mut system("fltmc.exe"), "").is_ok()
}

fn task() -> String {
    let xml = |p: &Path| p.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    // S-1-5-19 is Local Service. No end to how long it runs, on batteries too, and again if it stops.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>The server a StarScreen group of friends meets on.</Description></RegistrationInfo>
  <Triggers><BootTrigger><Enabled>true</Enabled></BootTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>S-1-5-19</UserId><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure><Interval>PT1M</Interval><Count>999</Count></RestartOnFailure>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>--data "{}"</Arguments></Exec></Actions>
</Task>"#,
        xml(&home().join(EXE)),
        xml(&kept())
    )
}

fn firewall_off() {
    let _ = run(system("netsh.exe").args(["advfirewall", "firewall", "delete", "rule", &format!("name={TASK}")]), "");
}

fn stop() {
    let _ = run(system("schtasks.exe").args(["/End", "/TN", TASK]), "");
}

/// Sets it up, or puts this version in place of the one that's there.
pub fn install() -> Res<()> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = home().join(EXE);
    stop();
    std::fs::create_dir_all(home()).map_err(|e| format!("can't make {}: {e}", home().display()))?;
    std::fs::create_dir_all(kept()).map_err(|e| format!("can't make {}: {e}", kept().display()))?;
    if me != to {
        // (The old one may take a moment to let go of its file.)
        let t = Instant::now();
        while let Err(e) = std::fs::copy(&me, &to) {
            if t.elapsed() > Duration::from_secs(10) {
                return Err(format!("can't write {}: {e}", to.display()));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    if answers() {
        return Err("a friends server is running on this PC already. Close it (or switch it off in StarScreen), and try again".into());
    }
    run(system("icacls.exe").arg(kept()).args(["/grant", "*S-1-5-19:(OI)(CI)M", "/T", "/Q"]), "couldn't let it keep places")?;
    let file = home().join("task.xml");
    let utf16: Vec<u8> = std::iter::once(0xFEFFu16).chain(task().encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&file, utf16).map_err(|e| e.to_string())?;
    let made = run(system("schtasks.exe").args(["/Create", "/F", "/TN", TASK, "/XML"]).arg(&file), "Windows didn't take the task");
    let _ = std::fs::remove_file(&file);
    made?;
    // Home networks only: from the internet it's reached through a tunnel, which comes from this PC.
    firewall_off();
    run(
        system("netsh.exe").args(["advfirewall", "firewall", "add", "rule", &format!("name={TASK}"), "dir=in", "action=allow", "protocol=TCP", &format!("localport={}", friends::PORT), "profile=private,domain"]).arg(format!("program={}", to.display())),
        "couldn't open the firewall at home",
    )?;
    run(system("schtasks.exe").args(["/Run", "/TN", TASK]), "couldn't start it")?;
    let t = Instant::now();
    while !answers() {
        if t.elapsed() > Duration::from_secs(15) {
            return Err(format!("it's set up, but doesn't answer on port {}: is another program using it?", friends::PORT));
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Ok(())
}

/// Takes all of it off, what it kept too.
pub fn remove() -> Res<()> {
    stop();
    let _ = run(system("schtasks.exe").args(["/Delete", "/F", "/TN", TASK]), "");
    firewall_off();
    let t = Instant::now();
    for d in [home(), kept()] {
        while let Err(e) = std::fs::remove_dir_all(&d) {
            if !d.exists() {
                break;
            }
            if t.elapsed() > Duration::from_secs(10) {
                return Err(format!("can't take {} away: {e}", d.display()));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    Ok(())
}

pub fn pause() {
    print!("\nPress Enter to close.");
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().lock().read_line(&mut String::new());
}

/// Does `--install` or `--remove`, as an administrator: Windows asks, and that copy has its own window.
pub fn as_admin(flag: &str) -> Res<bool> {
    if admin() {
        return if flag == "--install" { install() } else { remove() }.map(|()| true);
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let me = me.display().to_string().replace('\'', "''");
    run(
        system(r"WindowsPowerShell\v1.0\powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &format!("Start-Process -FilePath '{me}' -ArgumentList '{flag}','--pause' -Verb RunAs")]),
        "Windows didn't allow it",
    )
    .map(|()| false)
}

pub enum Choice {
    Run,
    Done,
}

/// What a double-click shows.
pub fn menu() -> Choice {
    println!("StarScreen friends server {}\n", env!("CARGO_PKG_VERSION"));
    println!("Your group of friends in StarScreen meets on this. It can't read what you share.\n");
    if answers() {
        println!("It's running on this PC now.");
        where_it_is();
        println!();
    }
    let have = installed();
    println!("  1  {}", if have { "Update it to this version" } else { "Set it up on this PC: it starts by itself with Windows" });
    println!("  2  Only run it now, until this window is closed");
    if have {
        println!("  3  Take it off this PC");
    }
    loop {
        print!("\nType a number and press Enter: ");
        let _ = std::io::stdout().flush();
        let mut l = String::new();
        if std::io::stdin().lock().read_line(&mut l).unwrap_or(0) == 0 {
            return Choice::Done;
        }
        let flag = match l.trim() {
            "1" => "--install",
            "2" => return Choice::Run,
            "3" if have => "--remove",
            _ => continue,
        };
        println!();
        match as_admin(flag) {
            Ok(true) => said(flag),
            Ok(false) => println!("It goes on in the other window."),
            Err(e) => println!("That didn't work: {e}."),
        }
        pause();
        return Choice::Done;
    }
}

pub fn said(flag: &str) {
    if flag == "--install" {
        println!("Done. The server is running, and starts with this PC from now on.");
        where_it_is();
        println!("\nThe PC has to be on and awake for your friends to reach it.");
    } else {
        println!("Done. It's off this PC.");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_task_is_whole() {
        let t = super::task();
        assert!(t.contains("StarScreen-Friends-Server.exe</Command>") && t.contains("<UserId>S-1-5-19</UserId>") && t.contains("PT0S"));
    }
}
