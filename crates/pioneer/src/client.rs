//! The settings calls (stage 1, section 4), as the menu makes them: `GET /settings`, `PUT` and `DELETE`
//! `/settings/<key>`, each at the address of the service that owns the setting. No key in 0.1.0.

use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub value: Value,
    pub default: Value,
    pub set: bool,
    /// The release's suggested model service, with `billed`, when it made one (the store's list).
    pub suggestion: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsList {
    pub list: i64,
    pub rev: i64,
    pub settings: BTreeMap<String, Setting>,
}

impl SettingsList {
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.settings.get(key).map(|s| &s.value)
    }
}

/// What came back from a service.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer<T> {
    Ok(T),
    /// The service answered with a refusal: `{ error, message }`.
    Refused { code: String, message: String },
    /// 409 `stale`: the setting changed after the writer's base revision; nothing was saved.
    Stale,
    /// Nothing answers at that address.
    NoAnswer(String),
}

fn agent() -> ureq::Agent {
    agent_waiting(3)
}

/// A write waits longer: the Datalake Service checks a new embedder with one call (up to 12 s) before it answers.
fn agent_waiting(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn finish(resp: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Answer<Value> {
    match resp {
        Err(e) => Answer::NoAnswer(e.to_string()),
        Ok(mut r) => {
            let status = r.status().as_u16();
            let body = r.body_mut().read_to_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            if (200..300).contains(&status) {
                Answer::Ok(v)
            } else if (status == 409 && v["error"] != "writers_busy") || v["error"] == "stale" {
                Answer::Stale
            } else {
                let fallback = match status {
                    401 => "unauthorized",
                    403 => "forbidden",
                    _ => "refused",
                };
                Answer::Refused {
                    code: v["error"].as_str().unwrap_or(fallback).to_string(),
                    message: v["message"].as_str().map(str::to_string).unwrap_or(format!("HTTP {status}")),
                }
            }
        }
    }
}

pub fn parse_list(v: &Value) -> Option<SettingsList> {
    let mut settings = BTreeMap::new();
    for (k, s) in v.get("settings")?.as_object()? {
        settings.insert(
            k.clone(),
            Setting {
                value: s.get("value").cloned().unwrap_or(Value::Null),
                default: s.get("default").cloned().unwrap_or(Value::Null),
                set: s.get("set").and_then(Value::as_bool).unwrap_or(false),
                suggestion: s.get("suggestion").filter(|v| v.is_object()).cloned(),
            },
        );
    }
    Some(SettingsList {
        list: v.get("list").and_then(Value::as_i64).unwrap_or(0),
        rev: v.get("rev").and_then(Value::as_i64).unwrap_or(0),
        settings,
    })
}

/// The settings list. The Gateway Service shows its list only with its launch secret (`bearer`); the
/// Datalake Service's is open.
pub fn get_settings(base: &str, bearer: Option<&str>) -> Answer<SettingsList> {
    match finish(with_bearer(agent().get(&format!("{base}/settings")), bearer).call()) {
        Answer::Ok(v) => match parse_list(&v) {
            Some(l) => Answer::Ok(l),
            None => Answer::Refused {
                code: "bad_answer".into(),
                message: format!("{base}/settings did not answer with a settings list"),
            },
        },
        Answer::Refused { code, message } => Answer::Refused { code, message },
        Answer::Stale => Answer::Refused { code: "stale".into(), message: String::new() },
        Answer::NoAnswer(e) => Answer::NoAnswer(e),
    }
}

/// The key as one path segment, percent-encoded.
pub fn encode_key(key: &str) -> String {
    let mut out = String::new();
    for b in key.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Writes to the Gateway Service's settings need its launch secret: sent as
/// `Authorization: Bearer <secret>` when the owner-only file holding it exists on this machine.
/// The Gateway Service keeps it in `<state>/settings-key` (`<data>/gateway/settings-key`, owner-only, rewritten at every start);
/// `PIONEER_GATEWAY_SECRET_FILE` names another.
pub fn gateway_secret_file(home: &crate::paths::Home, c: &crate::config::Config) -> std::path::PathBuf {
    match std::env::var_os("PIONEER_GATEWAY_SECRET_FILE") {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => c.data_dir(home, "gateway").join("settings-key"),
    }
}

pub fn gateway_secret(home: &crate::paths::Home, c: &crate::config::Config) -> Option<String> {
    read_secret(&gateway_secret_file(home, c))
}

/// Writes to the Datalake Service's settings send its settings key the same way when it runs on this machine and
/// keeps one: `<data>/datalake/settings-key` (owner-only); `PIONEER_DATALAKE_SECRET_FILE` names another. A
/// Datalake Service without that file takes writes with no key, so none is sent.
pub fn datalake_secret_file(home: &crate::paths::Home, c: &crate::config::Config) -> std::path::PathBuf {
    match std::env::var_os("PIONEER_DATALAKE_SECRET_FILE") {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => c.data_dir(home, "datalake").join("settings-key"),
    }
}

/// The Datalake Service's settings key, only when it runs on this machine: a key on this machine is never sent to
/// a Datalake Service elsewhere.
pub fn datalake_secret(home: &crate::paths::Home, c: &crate::config::Config) -> Option<String> {
    if !c.datalake.here {
        return None;
    }
    read_secret(&datalake_secret_file(home, c))
}

fn read_secret(path: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn with_bearer<B>(req: ureq::RequestBuilder<B>, bearer: Option<&str>) -> ureq::RequestBuilder<B> {
    match bearer {
        Some(b) => req.header("Authorization", &format!("Bearer {b}")),
        None => req,
    }
}

pub fn put_setting(base: &str, key: &str, value: Value, base_rev: i64, bearer: Option<&str>) -> Answer<Value> {
    let body = serde_json::json!({ "value": value, "by": "menu", "base_rev": base_rev });
    finish(with_bearer(agent_waiting(20).put(&format!("{base}/settings/{}", encode_key(key))), bearer).send_json(&body))
}

pub fn delete_setting(base: &str, key: &str, base_rev: i64, bearer: Option<&str>) -> Answer<Value> {
    let body = serde_json::json!({ "by": "menu", "base_rev": base_rev });
    finish(
        with_bearer(agent().delete(&format!("{base}/settings/{}", encode_key(key))), bearer)
            .force_send_body()
            .send_json(&body),
    )
}

/// A refusal in plain words, for the screens.
pub fn refusal_words(service: &str, code: &str, message: &str) -> String {
    match code {
        "unauthorized" | "forbidden" => {
            let _ = message;
            format!("{service} refused the change: it needs its launch secret, and this machine has none for it.")
        }
        "no_setting" => format!("{service} does not have this setting: {message}"),
        "editor_only" => format!("Change it in the Editor: {message}"),
        "settings_local_only" => format!("Change it on the machine {service} runs on: {message}"),
        "stale" => "It changed since this screen read it; nothing was saved. It shows what is set now: try again.".to_string(),
        // The memory is part-way through summarizing and cannot change its embedder this moment.
        "writers_busy" => "The memory is busy summarizing; nothing was saved. Try again in a moment.".to_string(),
        _ => format!("{service} refused the change: {message}"),
    }
}

/// A Datalake Service answers at this address (its settings list comes back).
pub fn reaches(base: &str) -> bool {
    matches!(get_settings(base, None), Answer::Ok(_))
}

/// The Gateway Service answers at this address: its settings call answers with the list, or refuses it for want
/// of the launch secret. Either shows its server and its own access check are up; no secret is read, so a start
/// that is rewriting the secret's file cannot make it look down.
pub fn gateway_answers(base: &str) -> bool {
    match get_settings(base, None) {
        Answer::Ok(_) => true,
        Answer::Refused { code, .. } => code == "unauthorized",
        _ => false,
    }
}

/// The Memory Builder Service's health: it answers at once from start, 200 with `ok` and a `status` saying
/// where it is ("waiting for the Datalake Service", "loading the tools", then "connected" or "connecting to the
/// Datalake Service's work"). Any of them means it started. None: nothing answers, or not its answer.
pub fn health_status(base: &str) -> Option<String> {
    match finish(agent().get(&format!("{base}/health")).call()) {
        Answer::Ok(v) if v["ok"] == true => Some(v["status"].as_str().unwrap_or("running").to_string()),
        _ => None,
    }
}

/// A part answers its own call at this address: the settings list, or the Memory Builder Service's health (in
/// any of its states: waiting for the Datalake Service and loading the tools count as started).
pub fn part_answers(part: crate::parts::Part, base: &str) -> bool {
    if part == crate::parts::Part::Gateway {
        return gateway_answers(base);
    }
    if part.ready_path() == "/settings" {
        return reaches(base);
    }
    health_status(base).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in reads the whole request before it answers: closing with part of it unread resets the
    /// connection, and the caller would see no answer instead of the stand-in's.
    fn read_request(s: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let length = text[..end]
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().to_string()))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if got.len() >= end + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&got).to_ascii_lowercase()
    }

    #[test]
    fn reads_the_agreed_answer_shape() {
        let v: Value = serde_json::from_str(
            r#"{"list":1,"rev":42,"settings":{"appearance.colours":{"value":"noctis","default":"tokyo-night","set":true}}}"#,
        )
        .unwrap();
        let l = parse_list(&v).unwrap();
        assert_eq!((l.list, l.rev), (1, 42));
        assert_eq!(l.value("appearance.colours").unwrap(), "noctis");
        assert!(l.settings["appearance.colours"].set);
        assert!(l.settings["appearance.colours"].suggestion.is_none());
        let s = parse_list(&serde_json::json!({"list":1,"rev":0,"settings":{"models.narrator":{"value":null,"default":null,"set":false,
            "suggestion":{"protocol":"chat","url":"http://127.0.0.1:11434/v1/chat/completions","model":"m","key_env":"","billed":true}}}})).unwrap();
        assert_eq!(s.settings["models.narrator"].suggestion.as_ref().unwrap()["billed"], true);
        let empty = parse_list(&serde_json::json!({"list":1,"rev":0,"settings":{}})).unwrap();
        assert!(empty.settings.is_empty());
    }

    #[test]
    fn keys_are_one_segment() {
        assert_eq!(encode_key("folders./home/me/work"), "folders.%2Fhome%2Fme%2Fwork");
        assert_eq!(encode_key("models.embedder"), "models.embedder");
    }

    #[test]
    fn a_memory_builder_waiting_for_the_datalake_has_started() {
        // 8618 is free for tests. One answer as the Memory Builder Service gives it at start.
        let l = std::net::TcpListener::bind("127.0.0.1:8618").unwrap();
        std::thread::spawn(move || {
            use std::io::Write;
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                read_request(&mut s);
                let body = r#"{"ok": true, "status": "waiting for the Datalake Service", "connected": false}"#;
                let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        let base = "http://127.0.0.1:8618";
        assert_eq!(health_status(base).as_deref(), Some("waiting for the Datalake Service"));
        assert!(part_answers(crate::parts::Part::MemoryBuilder, base));
    }

    #[test]
    fn a_busy_memory_is_not_mistaken_for_a_stale_screen() {
        // 8617 is free for tests. The Datalake Service's two 409s: the memory mid-summary, and a stale revision.
        let l = std::net::TcpListener::bind("127.0.0.1:8617").unwrap();
        std::thread::spawn(move || {
            use std::io::Write;
            for body in [r#"{"error":"writers_busy","message":"writers busy"}"#, r#"{"error":"stale"}"#] {
                let (mut s, _) = l.accept().unwrap();
                read_request(&mut s);
                let _ = write!(s, "HTTP/1.1 409 Conflict\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        let base = "http://127.0.0.1:8617";
        match put_setting(base, "models.embedder", serde_json::json!({}), 1, None) {
            Answer::Refused { code, .. } => assert!(refusal_words("The Datalake Service", &code, "").contains("busy summarizing")),
            other => panic!("{other:?}"),
        }
        assert!(matches!(put_setting(base, "models.embedder", serde_json::json!({}), 1, None), Answer::Stale));
    }

    #[test]
    fn nothing_answers_on_a_closed_port() {
        // Nothing listens on 8619 during unit tests.
        assert!(matches!(get_settings("http://127.0.0.1:8619", None), Answer::NoAnswer(_)));
    }

    #[test]
    fn the_gateway_answers_without_its_secret_and_shows_its_list_with_it() {
        // A stand-in for the Gateway Service: its list only with the launch secret, 401 without it.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::Write;
            for _ in 0..4 {
                let (mut s, _) = l.accept().unwrap();
                let req = read_request(&mut s);
                let (status, body) = if req.contains("authorization: bearer k1") {
                    ("200 OK", r#"{"list":1,"rev":3,"settings":{"appearance.colours":{"value":"noctis","default":"tokyo-night","set":true}}}"#)
                } else {
                    ("401 Unauthorized", r#"{"error":"unauthorized","message":"settings access requires Authorization: Bearer <settings-key>"}"#)
                };
                let _ = write!(s, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        assert!(part_answers(crate::parts::Part::Gateway, &base));
        assert!(!reaches(&base), "a refusal is not a Datalake Service's list");
        match get_settings(&base, Some("k1")) {
            Answer::Ok(l) => assert_eq!((l.rev, l.value("appearance.colours").unwrap().as_str()), (3, Some("noctis"))),
            other => panic!("{other:?}"),
        }
        assert!(matches!(get_settings(&base, None), Answer::Refused { code, .. } if code == "unauthorized"));
    }

    #[test]
    fn writes_to_a_datalake_on_this_machine_carry_its_settings_key_when_it_keeps_one() {
        // A stand-in for a Datalake Service that takes a settings write only with its key.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::Write;
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let req = read_request(&mut s);
                let (status, body) = if req.contains("authorization: bearer d1") {
                    ("200 OK", r#"{"ok":true}"#)
                } else {
                    ("401 Unauthorized", r#"{"error":"unauthorized","message":"settings writes need the settings key"}"#)
                };
                let _ = write!(s, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let home = crate::paths::Home::at(dir.path());
        let mut c = crate::config::Config::default();
        c.datalake.here = true;
        // No key file (a Datalake Service that keeps none): nothing is sent.
        assert_eq!(datalake_secret(&home, &c), None);
        let file = c.data_dir(&home, "datalake").join("settings-key");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "d1\n").unwrap();
        let key = datalake_secret(&home, &c);
        assert_eq!(key.as_deref(), Some("d1"));
        assert!(matches!(put_setting(&base, "models.embedder", serde_json::json!({}), 1, key.as_deref()), Answer::Ok(_)));
        assert!(matches!(put_setting(&base, "models.embedder", serde_json::json!({}), 1, None),
                         Answer::Refused { code, .. } if code == "unauthorized"));
        // A Datalake Service on another machine never gets this machine's key.
        c.datalake.here = false;
        assert_eq!(datalake_secret(&home, &c), None);
    }
}
