//! STAND-IN — not a real Pioneer service.
//!
//! The installer's own tests run without the real services. This tiny program takes the
//! place of the Gateway Service, the Datalake Service or the Memory Builder Service so the menu's whole
//! flow can be exercised: it reads `~/.pioneer/config` the way the real services will (stage 1), listens
//! on that part's port — `127.0.0.1` unless the part's "reachable" switch is on, then every interface —
//! and answers `GET /settings` with an empty list. Nothing of the real services' code is in here.
//!
//! As the Gateway Service it also behaves as the real one does: writes (`PUT`, `DELETE`) need its
//! launch secret as `Authorization: Bearer <secret>`, kept in an owner-only file, `<state>/settings-key`
//! (`<data>/gateway/settings-key`, rewritten at every start; or `PIONEER_GATEWAY_SECRET_FILE`);
//! reads stay open. Editor-only keys answer 403 `editor_only`: `models.dictation`,
//! `harness.agents.*`, and a change to a folder's `rules` or `agent_rules`.
//!
//! Its list holds the two settings the install writes: `agents.codex.executable` and
//! `agents.claude.executable` (text or null), kept in `<data>/gateway/stand-in-settings.json`. Every other key
//! answers 404 `no_setting`.
//!
//! Usage: `pioneer-standin --part gateway|datalake|memory_builder`

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let part = match args.iter().position(|a| a == "--part").and_then(|i| args.get(i + 1)) {
        Some(p) if ["gateway", "datalake", "memory_builder"].contains(&p.as_str()) => p.clone(),
        _ => {
            eprintln!("usage: pioneer-standin --part gateway|datalake|memory_builder");
            std::process::exit(2);
        }
    };
    let home = std::env::var_os("PIONEER_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".pioneer")))
        .expect("HOME is not set");
    let text = std::fs::read_to_string(home.join("config")).unwrap_or_else(|e| {
        eprintln!("cannot read {}: {e}", home.join("config").display());
        std::process::exit(1);
    });
    let config: toml::Table = text.parse().unwrap_or_else(|e| {
        eprintln!("{} is not valid TOML: {e}", home.join("config").display());
        std::process::exit(1);
    });
    let table = config.get(&part).and_then(|v| v.as_table());
    let default_port = match part.as_str() {
        "gateway" => 8700,
        "datalake" => 8701,
        _ => 8702,
    };
    let port = table
        .and_then(|t| t.get("port"))
        .and_then(|v| v.as_integer())
        .unwrap_or(default_port);
    let reachable = table
        .and_then(|t| t.get("reachable"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let data = config.get("data").and_then(|v| v.as_str()).unwrap_or("~/.pioneer/data");
    let home_dir = std::env::var("HOME").unwrap_or_default();
    let data = match data.strip_prefix("~/") {
        Some(rest) => PathBuf::from(&home_dir).join(rest),
        None => PathBuf::from(data),
    };
    let store = std::sync::Arc::new(Store::open(data.join("gateway/stand-in-settings.json"), part == "gateway"));
    let secret = if part == "gateway" {
        let file = std::env::var_os("PIONEER_GATEWAY_SECRET_FILE")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data.join("gateway/settings-key"));
        Some(launch_secret(&file))
    } else {
        None
    };
    let secret = std::sync::Arc::new(secret);
    // Reachable: every interface, IPv6 and IPv4 together where the machine has IPv6.
    let bind = if reachable { "::" } else { "127.0.0.1" };
    let listener = TcpListener::bind((bind, port as u16))
        .or_else(|e| if reachable { TcpListener::bind(("0.0.0.0", port as u16)) } else { Err(e) })
        .unwrap_or_else(|e| {
        eprintln!("cannot listen on {bind}:{port}: {e}");
        std::process::exit(1);
    });
    println!("STAND-IN for {part} (not the real service): listening on {bind}:{port}");
    for stream in listener.incoming().flatten() {
        let part = part.clone();
        let secret = secret.clone();
        let store = store.clone();
        std::thread::spawn(move || answer(stream, &part, secret.as_ref().as_ref(), &store));
    }
}

/// Makes this launch's secret and writes it owner-only, replacing the last one (rewritten at every start).
fn launch_secret(file: &std::path::Path) -> String {
    use std::io::Read;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let _ = std::fs::remove_file(file);
    let mut bytes = [0u8; 24];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).expect("random");
    let secret: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)
        .expect("cannot write the launch secret");
    f.write_all(secret.as_bytes()).expect("cannot write the launch secret");
    let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
    secret
}

/// The Gateway Service's editor-only keys: where dictation's speech goes, a native agent's model service, and a
/// folder's kept approvals (here: any write naming `rules` or `agent_rules`, or a folder put back).
fn editor_only(path: &str, method: &str, body: &[u8]) -> bool {
    let key = path.trim_start_matches("/settings/");
    let body = String::from_utf8_lossy(body);
    key == "models.dictation"
        || key.starts_with("harness.agents.")
        || (key.starts_with("folders.") && (method == "DELETE" || body.contains("\"rules\"") || body.contains("\"agent_rules\"")))
}

/// The settings the install writes into the Gateway Service.
const KEYS: [&str; 2] = ["agents.codex.executable", "agents.claude.executable"];

/// The stand-in's settings list: the Gateway's two agent keys, kept in a file; empty for the other parts.
struct Store {
    file: PathBuf,
    keys: &'static [&'static str],
    state: std::sync::Mutex<serde_json::Value>,
}

impl Store {
    fn open(file: PathBuf, gateway: bool) -> Store {
        let state = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({ "rev": 0, "values": {} }));
        Store { file, keys: if gateway { &KEYS } else { &[] }, state: std::sync::Mutex::new(state) }
    }
    fn list(&self) -> String {
        let s = self.state.lock().unwrap();
        let mut settings = serde_json::Map::new();
        for k in self.keys {
            let v = s["values"].get(*k).cloned().unwrap_or(serde_json::Value::Null);
            let set = !v.is_null();
            settings.insert((*k).into(), serde_json::json!({ "value": v, "default": null, "set": set }));
        }
        serde_json::json!({ "list": 1, "rev": s["rev"], "settings": settings }).to_string()
    }
    /// A write: `Err` is the refusal's status and body.
    fn write(&self, key: &str, value: Option<serde_json::Value>, base_rev: Option<i64>) -> Result<String, (&'static str, String)> {
        if !self.keys.contains(&key) {
            return Err(("404 Not Found", r#"{"error":"no_setting","message":"not in the stand-in's settings list","detail":null}"#.into()));
        }
        let value = value.unwrap_or(serde_json::Value::Null);
        if !(value.is_null() || value.is_string()) {
            return Err(("422 Unprocessable Entity", r#"{"error":"bad_value","message":"text or null","detail":null}"#.into()));
        }
        let mut s = self.state.lock().unwrap();
        let rev = s["rev"].as_i64().unwrap_or(0);
        if base_rev.is_some_and(|b| b < rev) {
            return Err(("409 Conflict", r#"{"error":"stale","message":"changed since","detail":null}"#.into()));
        }
        s["rev"] = (rev + 1).into();
        s["values"][key] = value;
        if let Some(d) = self.file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&self.file, s.to_string());
        Ok(serde_json::json!({ "rev": rev + 1 }).to_string())
    }
}

fn answer(mut stream: TcpStream, part: &str, secret: Option<&String>, store: &Store) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    // Read and drop the headers and any body, so the reply is not cut short by unread input.
    let mut length = 0usize;
    let mut bearer = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) if line == "\r\n" || line == "\n" => break,
            Ok(_) => {
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    if name.eq_ignore_ascii_case("authorization") {
                        bearer = value.trim().strip_prefix("Bearer ").unwrap_or("").trim().to_string();
                    }
                }
            }
        }
    }
    let mut body = vec![0u8; length.min(1 << 20)];
    let _ = std::io::Read::read_exact(&mut reader, &mut body);
    let mut words = request_line.split_whitespace();
    let method = words.next().unwrap_or("");
    let path = words.next().unwrap_or("");
    let (status, body) = match (method, path) {
        ("GET", "/settings") => ("200 OK", store.list()),
        ("GET", "/health") => ("200 OK", format!(r#"{{"ok":true,"part":"{part}","stand_in":true}}"#)),
        ("GET", p) if p.starts_with("/settings/") => (
            "404 Not Found",
            r#"{"error":"no_setting","message":"the stand-in's settings list (list 1) is empty","detail":null}"#.to_string(),
        ),
        ("PUT" | "DELETE", p) if p.starts_with("/settings/") && secret.is_some_and(|s| *s != bearer) => (
            "401 Unauthorized",
            r#"{"error":"unauthorized","message":"a write needs the Gateway Service's launch secret","detail":null}"#.to_string(),
        ),
        ("PUT" | "DELETE", p) if part == "gateway" && editor_only(p, method, &body) => (
            "403 Forbidden",
            format!(
                r#"{{"error":"editor_only","message":"{} may only be changed in the Editor; change it in the Editor","detail":null}}"#,
                p.trim_start_matches("/settings/")
            ),
        ),
        ("PUT" | "DELETE", p) if p.starts_with("/settings/") => {
            let key = p.trim_start_matches("/settings/");
            let b: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
            let value = if method == "PUT" { b.get("value").cloned() } else { None };
            match store.write(key, value, b.get("base_rev").and_then(|v| v.as_i64())) {
                Ok(ok) => ("200 OK", ok),
                Err(e) => e,
            }
        }
        _ => (
            "404 Not Found",
            r#"{"error":"not_found","message":"no such call on the stand-in","detail":null}"#.to_string(),
        ),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nX-Pioneer-Stand-In: {part}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}
