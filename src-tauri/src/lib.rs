//! FrameCast
//!
//! Ablauf:
//!   iPhone --AirPlay--> UxPlay --(JPEG pro Bild, TCP 50555)--> diese App
//!   diese App --(MJPEG über HTTP, 127.0.0.1:50556)--> <img> im Fenster
//!
//! Zusätzlich beobachtet die App über Windows, ob das iPhone per Bluetooth
//! verbunden ist, und holt dann das Fenster nach vorne.

use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::thread;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, State, WebviewWindow};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const RECEIVER_NAME: &str = "FrameCast";
const UXPLAY_PORT: u16 = 50555;
const STREAM_PORT: u16 = 50556;

// ---------------------------------------------------------------------------
// Gemeinsamer Zustand
// ---------------------------------------------------------------------------

/// Das jeweils neueste Bild plus Zähler; HTTP-Clients warten per Condvar auf neue Bilder.
#[derive(Default)]
struct FrameHub {
    latest: Mutex<(u64, Arc<Vec<u8>>)>,
    changed: Condvar,
}

impl FrameHub {
    fn publish(&self, frame: Vec<u8>) {
        let mut g = self.latest.lock().unwrap();
        g.0 += 1;
        g.1 = Arc::new(frame);
        drop(g);
        self.changed.notify_all();
    }
}

struct AppState {
    children: Mutex<Vec<Child>>,
    started: Once,
    start_error: Mutex<Option<String>>,
    pinned: AtomicBool,
}

#[derive(Clone, Serialize)]
struct ClientInfo {
    name: String,
    model: String,
}

#[derive(Clone, Serialize)]
struct BtInfo {
    connected: bool,
    name: String,
}

#[derive(Serialize)]
struct StartInfo {
    receiver: String,
    error: Option<String>,
}

// ---------------------------------------------------------------------------
// JPEG-Hilfen
// ---------------------------------------------------------------------------

fn find(hay: &[u8], needle: [u8; 2], from: usize) -> Option<usize> {
    if hay.len() < 2 || from >= hay.len() - 1 {
        return None;
    }
    hay[from..].windows(2).position(|w| w == needle).map(|p| p + from)
}

/// Breite und Höhe aus dem SOF-Abschnitt eines JPEG lesen.
fn jpeg_size(j: &[u8]) -> Option<(u16, u16)> {
    let mut i = 2;
    while i + 9 < j.len() {
        if j[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = j[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            let h = u16::from_be_bytes([j[i + 5], j[i + 6]]);
            let w = u16::from_be_bytes([j[i + 7], j[i + 8]]);
            return Some((w, h));
        }
        if m == 0xD8 || m == 0x01 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([j[i + 2], j[i + 3]]) as usize;
        i += 2 + len;
    }
    None
}

// ---------------------------------------------------------------------------
// Bilder von UxPlay empfangen
// ---------------------------------------------------------------------------

fn run_frame_receiver(app: AppHandle, hub: Arc<FrameHub>) {
    let listener = match TcpListener::bind(("127.0.0.1", UXPLAY_PORT)) {
        Ok(l) => l,
        Err(e) => {
            set_error(&app, format!("Port {UXPLAY_PORT} ist belegt: {e}"));
            return;
        }
    };
    for stream in listener.incoming().flatten() {
        let app = app.clone();
        let hub = hub.clone();
        thread::spawn(move || handle_uxplay_connection(stream, app, hub));
    }
}

fn handle_uxplay_connection(mut s: TcpStream, app: AppHandle, hub: Arc<FrameHub>) {
    let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
    let mut chunk = vec![0u8; 256 * 1024];
    let mut landscape: Option<bool> = None;
    let mut streaming = false;
    let mut scan_from = 0usize;

    loop {
        let n = match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);

        // JPEGs beginnen mit FF D8 und enden mit FF D9 (jpegenc schreibt keine Vorschaubilder).
        loop {
            let Some(start) = find(&buf, [0xFF, 0xD8], 0) else {
                buf.clear();
                scan_from = 0;
                break;
            };
            let Some(end) = find(&buf, [0xFF, 0xD9], (start + 2).max(scan_from)) else {
                if start > 0 {
                    buf.drain(..start);
                }
                scan_from = buf.len().saturating_sub(1);
                break;
            };
            let frame = buf[start..end + 2].to_vec();
            buf.drain(..end + 2);
            scan_from = 0;

            if let Some((w, h)) = jpeg_size(&frame) {
                let l = w > h;
                if landscape != Some(l) {
                    landscape = Some(l);
                    let _ = app.emit("orientation", l);
                }
            }
            if !streaming {
                streaming = true;
                let _ = app.emit("mirror-state", true);
            }
            hub.publish(frame);
        }
    }
    if streaming {
        let _ = app.emit("mirror-state", false);
    }
}

// ---------------------------------------------------------------------------
// Bilder als MJPEG an das Fenster liefern
// ---------------------------------------------------------------------------

fn run_stream_server(hub: Arc<FrameHub>) {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", STREAM_PORT)) else { return };
    for stream in listener.incoming().flatten() {
        let hub = hub.clone();
        thread::spawn(move || serve_mjpeg(stream, hub));
    }
}

fn serve_mjpeg(mut s: TcpStream, hub: Arc<FrameHub>) {
    let mut req = [0u8; 4096];
    let _ = s.read(&mut req);
    let _ = s.set_nodelay(true);
    let head = b"HTTP/1.1 200 OK\r\n\
Content-Type: multipart/x-mixed-replace; boundary=frame\r\n\
Cache-Control: no-cache, no-store\r\n\
Connection: close\r\n\r\n\
--frame\r\n";
    if s.write_all(head).is_err() {
        return;
    }
    let mut seen = 0u64;
    loop {
        let frame = {
            let mut g = hub.latest.lock().unwrap();
            while g.0 == seen {
                g = hub.changed.wait(g).unwrap();
            }
            seen = g.0;
            g.1.clone()
        };
        // Die Grenze direkt nach dem Bild senden, damit der Browser es sofort anzeigt.
        let part = format!("Content-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", frame.len());
        if s.write_all(part.as_bytes()).is_err()
            || s.write_all(&frame).is_err()
            || s.write_all(b"\r\n--frame\r\n").is_err()
        {
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// UxPlay starten
// ---------------------------------------------------------------------------

fn uxplay_path() -> PathBuf {
    if let Ok(p) = std::env::var("UXPLAY_EXE") {
        return PathBuf::from(p);
    }
    let user = std::env::var("USERNAME").unwrap_or_default();
    PathBuf::from(format!(r"C:\msys64\home\{user}\src\UxPlay\build\uxplay.exe"))
}

fn msys_bin() -> String {
    std::env::var("MSYS_UCRT_BIN").unwrap_or_else(|_| r"C:\msys64\ucrt64\bin".into())
}

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// "connection request from Emins iPhone (iPhone16,2) with deviceID = ..."
fn parse_client(line: &str) -> Option<ClientInfo> {
    let rest = line.split("connection request from ").nth(1)?;
    let rest = rest.split(" with deviceID").next()?;
    let open = rest.rfind(" (")?;
    let name = rest[..open].trim().to_string();
    let model = rest[open + 2..].trim_end_matches(')').to_string();
    Some(ClientInfo { name, model })
}

fn start_uxplay(app: &AppHandle) -> Result<Child, String> {
    let exe = uxplay_path();
    if !exe.exists() {
        return Err(format!("uxplay.exe nicht gefunden: {}", exe.display()));
    }
    let path = format!("{};{}", msys_bin(), std::env::var("PATH").unwrap_or_default());
    let sink = format!("jpegenc quality=85 ! tcpclientsink host=127.0.0.1 port={UXPLAY_PORT}");
    let mut cmd = Command::new(&exe);
    // -h265: neuere iPhones (z. B. iPhone 16 Pro) schicken das Bild als H.265;
    // ohne diese Option bricht UxPlay die Verbindung sofort ab.
    cmd.args(["-n", RECEIVER_NAME, "-nh", "-h265", "-s", "1080x1920", "-vs", &sink])
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = hidden(&mut cmd)
        .spawn()
        .map_err(|e| format!("UxPlay konnte nicht gestartet werden: {e}"))?;

    for pipe in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let app = app.clone();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                println!("[uxplay] {line}");
                if let Some(c) = parse_client(&line) {
                    let _ = app.emit("client", c);
                }
                if line.contains("lost connection with client") {
                    let _ = app.emit("mirror-state", false);
                }
            }
        });
    }
    Ok(child)
}

// ---------------------------------------------------------------------------
// Bluetooth: ist ein iPhone gerade verbunden?
// Eine dauerhaft laufende PowerShell fragt alle 2 s die Windows-Geräteeigenschaft
// "verbunden" für gekoppelte Bluetooth-Geräte mit "iPhone" im Namen ab.
// ---------------------------------------------------------------------------

const BT_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$key = '{83DA6326-97A6-4088-9453-A1923F573B29} 15'
while ($true) {
  $devs = Get-PnpDevice -Class Bluetooth | Where-Object { $_.FriendlyName -like '*iPhone*' -and $_.InstanceId -like 'BTH*\DEV_*' }
  $hit = $null
  foreach ($d in $devs) {
    if ((Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName $key).Data -eq $true) { $hit = $d.FriendlyName; break }
  }
  if ($hit) { "BT:1:$hit" } else { "BT:0:" }
  Start-Sleep -Seconds 2
}
"#;

fn start_bluetooth_watcher(app: &AppHandle) -> Option<Child> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", BT_SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = hidden(&mut cmd).spawn().ok()?;
    let out = child.stdout.take()?;
    let app = app.clone();
    thread::spawn(move || {
        let mut last: Option<bool> = None;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let Some(rest) = line.strip_prefix("BT:") else { continue };
            let connected = rest.starts_with('1');
            let name = rest.get(2..).unwrap_or("").trim().to_string();
            let _ = app.emit("bluetooth", BtInfo { connected, name });
            if connected && last == Some(false) {
                // iPhone hat sich gerade verbunden: Fenster nach vorne holen
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.unminimize();
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            last = Some(connected);
        }
    });
    Some(child)
}

fn set_error(app: &AppHandle, msg: String) {
    eprintln!("{msg}");
    if let Some(state) = app.try_state::<AppState>() {
        *state.start_error.lock().unwrap() = Some(msg.clone());
    }
    let _ = app.emit("error", msg);
}

// ---------------------------------------------------------------------------
// Befehle für die Oberfläche
// ---------------------------------------------------------------------------

/// Wird von der Oberfläche aufgerufen, sobald sie bereit ist (nur beim ersten Mal wird gestartet).
#[tauri::command]
fn start(app: AppHandle, state: State<'_, AppState>) -> StartInfo {
    state.started.call_once(|| {
        match start_uxplay(&app) {
            Ok(child) => state.children.lock().unwrap().push(child),
            Err(e) => set_error(&app, e),
        }
        if let Some(child) = start_bluetooth_watcher(&app) {
            state.children.lock().unwrap().push(child);
        }
    });
    StartInfo {
        receiver: RECEIVER_NAME.into(),
        error: state.start_error.lock().unwrap().clone(),
    }
}

#[tauri::command]
fn window_action(window: WebviewWindow, state: State<'_, AppState>, action: String) -> bool {
    match action.as_str() {
        "close" => {
            let _ = window.close();
        }
        "minimize" => {
            let _ = window.minimize();
        }
        "pin" => {
            let on = !state.pinned.load(Ordering::Relaxed);
            state.pinned.store(on, Ordering::Relaxed);
            let _ = window.set_always_on_top(on);
        }
        _ => {}
    }
    state.pinned.load(Ordering::Relaxed)
}

/// Hoch- oder Querformat: Fenster passend drehen.
#[tauri::command]
fn set_orientation(window: WebviewWindow, landscape: bool) {
    if let Ok(size) = window.inner_size() {
        let is_landscape = size.width > size.height;
        if is_landscape != landscape {
            let _ = window.set_size(PhysicalSize::new(size.height, size.width));
        }
    }
}

/// Fenster auf 85 % der nutzbaren Bildschirmhöhe setzen und am rechten Rand mittig platzieren.
fn fit_to_screen(w: &WebviewWindow) {
    let Ok(Some(m)) = w.current_monitor() else { return };
    let area = m.work_area();
    let h = (area.size.height as f64 * 0.85) as u32;
    let width = (h as f64 * 430.0 / 890.0) as u32;
    let x = area.position.x + area.size.width as i32 - width as i32 - (area.size.width as i32 / 20);
    let y = area.position.y + (area.size.height as i32 - h as i32) / 2;
    let _ = w.set_size(PhysicalSize::new(width, h));
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

// ---------------------------------------------------------------------------

pub fn run() {
    let hub = Arc::new(FrameHub::default());

    let app = tauri::Builder::default()
        .manage(AppState {
            children: Mutex::new(Vec::new()),
            started: Once::new(),
            start_error: Mutex::new(None),
            pinned: AtomicBool::new(false),
        })
        .setup({
            let hub = hub.clone();
            move |app| {
                if let Some(w) = app.get_webview_window("main") {
                    fit_to_screen(&w);
                }
                let handle = app.handle().clone();
                let h1 = hub.clone();
                thread::spawn(move || run_frame_receiver(handle, h1));
                let h2 = hub.clone();
                thread::spawn(move || run_stream_server(h2));
                Ok(())
            }
        })
        .invoke_handler(tauri::generate_handler![start, window_action, set_orientation])
        .build(tauri::generate_context!())
        .expect("Tauri-App konnte nicht erstellt werden");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            let state = handle.state::<AppState>();
            for mut child in state.children.lock().unwrap().drain(..) {
                let _ = child.kill();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_client_line() {
        let c = parse_client("connection request from Emins iPhone (iPhone16,2) with deviceID = AA:BB").unwrap();
        assert_eq!(c.name, "Emins iPhone");
        assert_eq!(c.model, "iPhone16,2");
    }
}
