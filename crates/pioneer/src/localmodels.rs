//! Local models: the menu's side of Pioneer Model Manager, which comes with the Memory store.
//!
//! The menu never decides what is downloaded: it shows the program's own plan (`plan --json`), and on "I accept"
//! hands back that plan's id (`fetch --accept`). Then it gives the models their key, writes and starts their
//! service, restarts the memory's services when the key is new (they read keys only at start), waits for the
//! models to answer and loads them, so the memory's first call is not a cold start.

use crate::actions::{Report, Step, installed_list};
use crate::config::{Config, write_private};
use crate::parts::Part;
use crate::paths::Home;
use crate::secrets::{self, Secrets};
use crate::system;
use anyhow::{Context, bail};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The key the memory sends to the local models; a `MODEL_KEY_` name, as every model service's key must be.
pub const KEY: &str = "MODEL_KEY_LOCAL";
pub const UNIT: &str = "pioneer-models.service";
pub const PIECE: &str = "modelmanager";

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Device {
    pub name: String,
    pub mib: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PlanFile {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub maker: String,
    #[serde(default)]
    pub prepared_by: String,
    pub licence: String,
    pub file: String,
    pub source: String,
    pub size: u64,
    pub present: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Need {
    pub library: String,
    pub what: String,
    pub how: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Plan {
    pub id: String,
    pub profile: String,
    pub profile_summary: String,
    pub device: Option<Device>,
    pub files: Vec<PlanFile>,
    pub download_bytes: u64,
    pub free_bytes: Option<u64>,
    pub needs: Vec<Need>,
    pub ready: bool,
}

impl Plan {
    /// The models the summarizer and the embedder slots use, by the id the server knows them by.
    pub fn model_for(&self, kind: &str) -> Option<&PlanFile> {
        self.files.iter().find(|f| f.kind == kind)
    }
}

/// Where the local models stand on this machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// No Model Manager here (no Memory store, or a release without it).
    Unavailable,
    /// Nothing accepted or downloaded yet.
    Off,
    /// Downloaded, and turned off.
    Downloaded,
    /// Running.
    On,
    /// Turned on, but its service is not running.
    Stopped,
    /// Turned on, and stopped because llama.cpp could not use the graphics card (the Model Manager's exit 3).
    NoGraphics,
}

pub fn program(home: &Home) -> Option<PathBuf> {
    let list = installed_list(home).ok()?.0;
    let piece = list.parts.get(PIECE)?;
    let p = home.part_bin(piece.folder_name(PIECE)).join("pioneer-modelmanager");
    p.exists().then_some(p)
}

pub fn data(home: &Home, c: &Config) -> PathBuf {
    c.data_dir(home, "models")
}

fn key_file(home: &Home, c: &Config) -> PathBuf {
    data(home, c).join("api-key")
}

pub(crate) fn run(home: &Home, args: &[&str]) -> anyhow::Result<String> {
    let c = Config::load(home)?;
    let prog = program(home).context("Pioneer Model Manager is not on this machine; it comes with the Memory store")?;
    let o = Command::new(&prog).args(args).arg("--data").arg(data(home, &c)).output()?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("pioneer-modelmanager: "));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn plan(home: &Home) -> anyhow::Result<Plan> {
    serde_json::from_str(&run(home, &["plan", "--json"])?).context("Pioneer Model Manager's plan is not readable")
}

pub fn licences(home: &Home) -> anyhow::Result<String> {
    run(home, &["licences"])
}

pub fn state(home: &Home) -> State {
    let Ok(c) = Config::load(home) else { return State::Unavailable };
    if program(home).is_none() || !c.datalake.here {
        return State::Unavailable;
    }
    let accepted = data(home, &c).join("accepted.toml").exists();
    let enabled = system::systemctl(&["is-enabled", UNIT]).map(|s| s.trim() == "enabled").unwrap_or(false);
    match (accepted, enabled, system::unit_state(UNIT).running()) {
        (_, true, true) => State::On,
        (_, true, false) if stopped_for_hardware() => State::NoGraphics,
        (_, true, false) => State::Stopped,
        (true, false, _) => State::Downloaded,
        _ => State::Off,
    }
}

/// The service's last run ended with the Model Manager's "wrong hardware" exit.
fn stopped_for_hardware() -> bool {
    system::systemctl(&["show", "-p", "ExecMainStatus", "--value", UNIT]).map(|s| s.trim() == "3").unwrap_or(false)
}

/// After the graphics card could not be used: the same files, on the processor. Nothing is downloaded.
pub fn run_on_cpu(home: &Home) -> anyhow::Result<Report> {
    let mut c = Config::load(home)?;
    c.models.cpu = true;
    c.save(home)?;
    turn_back_on(home)
}

/// Writes the models' key file from `MODEL_KEY_LOCAL` (the service's environment, else ~/.pioneer/secrets):
/// owner-only, through a new file and a rename, never through a link. The service runs this at each start.
pub fn write_key_file(home: &Home, path: &Path) -> anyhow::Result<()> {
    let value = match std::env::var(KEY).ok().filter(|v| !v.is_empty()) {
        Some(v) => v,
        None => Secrets::load(home)?.get(KEY).map(str::to_string).with_context(|| format!("{KEY} is not set in ~/.pioneer/secrets"))?,
    };
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if m.file_type().is_symlink() {
            bail!("{} is a symbolic link; the key is not written through it", path.display());
        }
    }
    write_private(path, format!("{value}\n").as_bytes())
}

/// Makes the key when there is none. True when it was made now (the memory's services must restart to read it).
fn ensure_key(home: &Home) -> anyhow::Result<bool> {
    let mut s = Secrets::load(home)?;
    if s.is_set(KEY) {
        return Ok(false);
    }
    s.set(KEY, &secrets::random_token(32)?)?;
    s.save(home)?;
    Ok(true)
}

fn answers(port: u16) -> bool {
    Command::new("curl")
        .args(["-s", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "2"])
        .arg(format!("http://127.0.0.1:{port}/health"))
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "200")
        .unwrap_or(false)
}

/// A file's size in words: `2.7 GB`, `636 MB`, `94 KB`.
pub fn size_words(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{} MB", (bytes + 500_000) / 1_000_000)
    } else {
        format!("{} KB", (bytes + 500) / 1_000)
    }
}

/// Runs one of the Model Manager's downloads (`fetch` or `speech fetch`) and shows its lines as it goes: each
/// file as it starts, every tenth of it, and its check. `Some(why)` when it stopped, in its own words.
pub(crate) fn fetch_shown(prog: &Path, args: &[&str], dir: &Path, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Option<String>> {
    let mut child = Command::new(prog).args(args).arg("--data").arg(dir).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut shown = std::collections::HashMap::new();
    for line in BufReader::new(child.stdout.take().context("its output")?).lines().map_while(Result::ok) {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["file", name, size] => progress(&format!("Downloading {name} ({})", size_words(size.parse().unwrap_or(0)))),
            ["progress", name, got, size] => {
                let pct = got.parse::<u64>().unwrap_or(0) * 100 / size.parse::<u64>().unwrap_or(1).max(1);
                let last = shown.entry(name.to_string()).or_insert(0u64);
                if pct >= *last + 10 && pct < 100 {
                    *last = pct - pct % 10;
                    progress(&format!("  {name}: {pct}%"));
                }
            }
            ["checked", name] => progress(&format!("Checked {name}")),
            _ => {}
        }
    }
    let mut err = String::new();
    use std::io::Read;
    child.stderr.take().map(|mut e| e.read_to_string(&mut err));
    if child.wait()?.success() {
        Ok(None)
    } else {
        Ok(Some(err.trim().trim_start_matches("pioneer-modelmanager: ").to_string()))
    }
}

/// Downloads the accepted plan, starts the models and loads them. The slots are saved by the menu afterwards.
pub fn turn_on(home: &Home, accept: &str, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let c = Config::load(home)?;
    let prog = program(home).context("Pioneer Model Manager is not on this machine; it comes with the Memory store")?;
    let dir = data(home, &c);

    // 1. The download: exactly the plan the person accepted, each file checked before it is kept.
    if let Some(why) = fetch_shown(&prog, &["fetch", "--accept", accept], &dir, progress)? {
        report.failed = Some(why);
        return Ok(report);
    }
    report.steps.push(Step::ok("Downloaded and checked the models", ""));

    // 2. The key, and the memory's services told about it when it is new.
    let new_key = ensure_key(home)?;
    write_key_file(home, &key_file(home, &c))?;
    if new_key {
        for p in [Part::Datalake, Part::MemoryBuilder].into_iter().filter(|p| p.here(&c)) {
            progress(&format!("Restarting {} so it has the models' key", p.name()));
            system::systemctl(&["restart", p.unit()])?;
            if !crate::actions::wait_answers(p, p.base_url(&c), None, 60) {
                report.failed = Some(format!("{} did not come back after its restart", p.title()));
                return Ok(report);
            }
        }
        report.steps.push(Step::ok("Gave the memory the models' key", KEY));
    }

    // 3. Their service: written, enabled, started; it answers; both models loaded.
    let (list, _) = installed_list(home)?;
    let text = system::unit_text(home, &c, &list, UNIT)?;
    std::fs::create_dir_all(home.units())?;
    std::fs::write(home.units().join(UNIT), text)?;
    system::systemctl(&["daemon-reload"])?;
    // Earlier failed starts count against systemd's limit, which would refuse this one.
    let _ = system::systemctl(&["reset-failed", UNIT]);
    system::systemctl(&["enable", "--now", UNIT])?;
    progress("Starting the models");
    if let Some(why) = wait_started(c.models.port) {
        report.failed = Some(format!("The models did not start: {why}"));
        return Ok(report);
    }
    progress("Loading both models");
    let kf = key_file(home, &c);
    let o = Command::new(&prog)
        .args(["warm", "--port", &c.models.port.to_string(), "--api-key-file"])
        .arg(&kf)
        .arg("--data")
        .arg(&dir)
        .output()?;
    if !o.status.success() {
        report.failed = Some(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("pioneer-modelmanager: ").to_string());
        return Ok(report);
    }
    report.steps.push(Step::ok("Started the models", format!("on 127.0.0.1:{}, this machine only", c.models.port)));
    Ok(report)
}

/// Waits until the models answer; else why they did not, as soon as systemd has stopped trying.
fn wait_started(port: u16) -> Option<String> {
    let until = Instant::now() + Duration::from_secs(120);
    while !answers(port) {
        if !matches!(system::unit_state(UNIT).word(), "running" | "starting") {
            return Some(why_stopped().unwrap_or_else(|| "see Settings › Services".into()));
        }
        if Instant::now() > until {
            return Some("they did not answer within two minutes; see Settings › Services".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    None
}

/// Why the models stopped, from their service's log.
pub fn why_stopped() -> Option<String> {
    reason(&system::last_log_lines(UNIT, 20).into_iter().map(|(_, l)| l).collect::<Vec<_>>())
}

/// The Model Manager's own last words; systemd's lines about the restarts come after them. Without any, the end
/// of the log.
fn reason(lines: &[String]) -> Option<String> {
    if let Some(l) = lines.iter().rev().find_map(|l| l.strip_prefix("pioneer-modelmanager: ")) {
        return Some(l.trim().to_string());
    }
    let last = lines[lines.len().saturating_sub(3)..].join(" ");
    (!last.trim().is_empty()).then_some(last)
}

/// Stops the models and keeps what was downloaded.
pub fn turn_off() -> Report {
    let mut report = Report::default();
    match system::systemctl(&["disable", "--now", UNIT]) {
        Ok(_) => report.steps.push(Step::ok("Stopped the local models", "the downloaded files are kept")),
        Err(e) => report.steps.push(Step::bad("Stopping the local models", e.to_string())),
    }
    report
}

/// Starts them again, with nothing to download.
pub fn turn_back_on(home: &Home) -> anyhow::Result<Report> {
    let c = Config::load(home)?;
    write_key_file(home, &key_file(home, &c))?;
    let (list, _) = installed_list(home)?;
    std::fs::write(home.units().join(UNIT), system::unit_text(home, &c, &list, UNIT)?)?;
    system::systemctl(&["daemon-reload"])?;
    // Earlier failed starts count against systemd's limit, which would refuse this one.
    let _ = system::systemctl(&["reset-failed", UNIT]);
    system::systemctl(&["enable", "--now", UNIT])?;
    let mut report = Report::default();
    match wait_started(c.models.port) {
        None => report.steps.push(Step::ok("Started the local models", format!("on 127.0.0.1:{}", c.models.port))),
        Some(why) => report.failed = Some(format!("The local models did not start: {why}")),
    }
    Ok(report)
}

/// Stops them and deletes everything they brought: the files, their service, their key.
pub fn delete(home: &Home) -> Report {
    // Never turned on: there is no service to stop, and systemd calls stopping it a failure.
    let mut report = if home.units().join(UNIT).exists() { turn_off() } else { Report::default() };
    match run(home, &["remove"]) {
        Ok(_) => report.steps.push(Step::ok("Deleted the downloaded models", "")),
        Err(e) => report.steps.push(Step::bad("Deleting the downloaded models", e.to_string())),
    }
    forget(home);
    report
}

/// The service file, the key file, the key and the acceptance: gone. Used by Delete and when the Memory store is
/// removed. Downloaded files kept with the data stay checked, but using them again asks for the licences again.
pub fn forget(home: &Home) {
    let _ = system::systemctl(&["disable", "--now", UNIT]);
    if let Ok(mut c) = Config::load(home) {
        if c.models.cpu {
            c.models.cpu = false;
            let _ = c.save(home);
        }
    }
    let _ = std::fs::remove_file(home.units().join(UNIT));
    let _ = system::systemctl(&["daemon-reload"]);
    if let Ok(c) = Config::load(home) {
        let _ = std::fs::remove_file(key_file(home, &c));
        let _ = std::fs::remove_file(data(home, &c).join("preset.ini"));
        let _ = std::fs::remove_file(data(home, &c).join("accepted.toml"));
    }
    if let Ok(mut s) = Secrets::load(home) {
        if s.is_set(KEY) {
            s.remove(KEY);
            let _ = s.save(home);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn deleting_models_that_were_never_turned_on_does_not_report_a_failed_stop() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let stop_failed = |r: Report| r.steps.iter().any(|s| s.label == "Stopping the local models");
        assert!(!stop_failed(delete(&home)));

        // the tests cannot reach a service manager, so stopping one that is there fails here
        std::fs::create_dir_all(home.units()).unwrap();
        std::fs::write(home.units().join(UNIT), "[Service]\n").unwrap();
        assert!(stop_failed(delete(&home)));
    }

    #[test]
    fn the_reason_is_the_model_managers_own_not_systemds_lines_after_it() {
        let lines = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let log = lines(&[
            "pioneer-modelmanager: an earlier reason",
            "pioneer-modelmanager: this machine needs libssl.so.3 first",
            "pioneer-models.service: Main process exited, code=exited, status=1/FAILURE",
            "pioneer-models.service: Start request repeated too quickly.",
            "pioneer-models.service: Failed with result 'exit-code'.",
            "Failed to start pioneer-models.service.",
        ]);
        assert_eq!(reason(&log).unwrap(), "this machine needs libssl.so.3 first");
        assert_eq!(reason(&lines(&["a", "b", "c", "d"])).unwrap(), "b c d");
        assert_eq!(reason(&[]), None);
    }

    #[test]
    fn reads_the_programs_plan() {
        let text = r#"{"id":"e7ce9ddaf23b9d52","profile":"gpu-8gb","profile_summary":"graphics card, 8 GB or more",
            "device":{"name":"NVIDIA GeForce RTX 3080","mib":12288},
            "files":[{"kind":"runner","id":"llama.cpp-b13559","name":"llama.cpp","maker":"the ggml authors","prepared_by":"",
                      "licence":"MIT","licence_source":"x","file":"a.tar.gz","source":"github.com","size":29481739,"sha256":"x","present":false},
                     {"kind":"chat","id":"qwen3.5-4b","name":"Qwen3.5 4B","maker":"Qwen","prepared_by":"unsloth",
                      "licence":"Apache-2.0","licence_source":"x","file":"b.gguf","source":"huggingface.co","size":2740937888,"sha256":"x","present":false}],
            "download_bytes":2770419627,"free_bytes":100,"needs":[],"licences":["Apache-2.0","MIT"],"ready":false}"#;
        let p: Plan = serde_json::from_str(text).unwrap();
        assert_eq!(p.model_for("chat").unwrap().id, "qwen3.5-4b");
        assert!(p.model_for("embeddings").is_none());
        assert_eq!(p.device.unwrap().mib, 12288);
    }

    #[test]
    fn removing_the_memory_store_withdraws_the_acceptance_and_keeps_the_files() {
        let d = tempfile::tempdir().unwrap();
        let home = Home::at(d.path());
        std::fs::create_dir_all(home.root()).unwrap();
        let c = Config::load(&home).unwrap();
        let dir = data(&home, &c);
        std::fs::create_dir_all(dir.join("files")).unwrap();
        for f in ["accepted.toml", "api-key", "preset.ini", "files/model.gguf"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        forget(&home);
        assert!(!dir.join("accepted.toml").exists() && !dir.join("api-key").exists() && !dir.join("preset.ini").exists());
        assert!(dir.join("files/model.gguf").exists());
    }

    #[test]
    fn the_key_file_is_the_owners_alone_and_never_written_through_a_link() {
        let d = tempfile::tempdir().unwrap();
        let home = Home::at(d.path());
        std::fs::create_dir_all(home.root()).unwrap();
        let mut s = Secrets::parse("");
        s.set(KEY, "abc123").unwrap();
        s.save(&home).unwrap();
        let path = d.path().join("models/api-key");
        // SAFETY: the test owns this process's environment for this variable.
        unsafe { std::env::remove_var(KEY) };
        write_key_file(&home, &path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "abc123\n");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        let victim = d.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        let link = d.path().join("models/link");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert!(write_key_file(&home, &link).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    }
}
