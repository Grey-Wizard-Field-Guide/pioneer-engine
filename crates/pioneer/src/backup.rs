//! `pioneer backup`, `pioneer verify` and `pioneer restore`: the Memory's backups from the command line.
//!
//! The backup tool that ships with the Datalake Service makes, checks and loads a backup. The menu's side is what
//! the tool never does: it finds the Memory on this machine, hands the tool the storage keys it needs and no others,
//! stops and starts the services, makes the new storage and changes `~/.pioneer/config`.
//!
//! A restore never writes into the memory in use. It loads into new storage beside it, with a one-time key that
//! reaches only that new storage, and changes over once the tool has checked what it loaded. The memory that was in
//! use stays on this machine, and is put back when anything fails.

use crate::actions::{self, Report, Step, installed_list, wait_answers};
use crate::client::{self, Answer};
use crate::config::{Config, NAMESPACE, assets_bucket_for, write_private};
use crate::localmodels::size_words;
use crate::parts::Part;
use crate::paths::Home;
use crate::secrets::{Secrets, random_token};
use crate::system;
use anyhow::{Context, bail};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const TOOL: &str = "inputs/tools/memory_backup.py";
const PYTHON: &str = "inputs/tools/.venv/bin/python";
/// The tool's lock, in the Memory's local folder: one backup or restore at a time, whoever starts it.
const LOCK: &str = "backup.lock";
/// The marker the tool leaves in a folder it was told to use.
const MARKER: &str = ".pioneer-backup.json";
/// The Datalake Service's local keys on this machine. No backup holds them; a restore carries them over.
const LOCAL_KEYS: [&str; 2] = ["settings-key", "ws-key"];

/// The Memory on this machine, as the backup tool needs it.
struct Memory {
    config: Config,
    program: PathBuf,
    state: PathBuf,
    storage: PathBuf,
}

impl Memory {
    fn here(home: &Home) -> anyhow::Result<Memory> {
        let config = Config::load(home)?;
        if !Part::Datalake.here(&config) {
            if config.datalake.address.is_empty() {
                bail!("the Memory store is not installed on this machine");
            }
            bail!("the Memory store is on another machine ({}); run this command there", config.datalake.address);
        }
        if config.datalake.bucket.is_empty() {
            bail!("datalake.bucket is not set in ~/.pioneer/config");
        }
        if !config.datalake.namespace.is_empty() && config.datalake.namespace != NAMESPACE {
            bail!("backups need datalake.namespace to be {NAMESPACE:?} in ~/.pioneer/config");
        }
        let list = installed_list(home).ok().map(|(l, _)| l);
        let folder = list.as_ref().and_then(|l| l.parts.get("datalake")).map(|p| p.folder_name("datalake").to_string());
        let program = home.part_bin(folder.as_deref().unwrap_or("datalake"));
        if !program.join(TOOL).is_file() || !program.join(PYTHON).exists() {
            bail!("this release of the Memory store has no backup tool; choose Update in the menu first");
        }
        Ok(Memory {
            state: config.data_dir(home, Part::Datalake.data_folder()),
            storage: config.data_dir(home, "seaweedfs"),
            program,
            config,
        })
    }

    /// The tool, with nothing of this terminal's environment but who and where the person is.
    fn tool(&self, home: &Home) -> Command {
        let mut c = Command::new(self.program.join(PYTHON));
        c.arg(self.program.join(TOOL)).arg("--json").env_clear().env("HOME", &home.home);
        for name in ["PATH", "USER", "LANG"] {
            if let Some(v) = std::env::var_os(name) {
                c.env(name, v);
            }
        }
        c.env("PYTHONDONTWRITEBYTECODE", "1").env("MALLOC_ARENA_MAX", "2").env("LANCE_CPU_THREADS", "2");
        c.stdin(Stdio::null());
        c
    }

    /// Lets the tool reach the storage: these buckets, with this key.
    fn storage_env(&self, c: &mut Command, bucket: &str, assets: &str, (access, secret): (&str, &str)) {
        let s = &self.config.seaweedfs;
        c.env("S3_ENDPOINT", format!("http://127.0.0.1:{}", s.s3_port))
            .env("S3_CATALOG", format!("http://127.0.0.1:{}", s.catalog_port))
            .env("S3_REGION", "us-east-1")
            .env("S3_ALLOW_HTTP", "true")
            .env("S3_BUCKET", bucket)
            .env("S3_ASSETS_BUCKET", assets)
            .env("S3_DATALAKE_ACCESS_KEY", access)
            .env("S3_DATALAKE_SECRET_KEY", secret);
    }

    /// The folders the tool must keep a backup out of.
    fn folders(&self, c: &mut Command) {
        c.arg("--state-dir").arg(&self.state).arg("--spike-dir").arg(&self.program).arg("--live-data-dir").arg(&self.storage);
    }
}

/// Words from the tool or from a backup's own files, safe to print: one line, no control characters.
fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

/// The tool's own refusal: its code, and its words for the person.
#[derive(Debug)]
struct Refused {
    code: String,
    why: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Refused {}

/// The end of what the tool wrote to its error output; the rest is read and dropped.
fn tail_of(mut from: impl Read) -> String {
    const KEPT: usize = 64 * 1024;
    let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
    while let Ok(n @ 1..) = from.read(&mut buf) {
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > 2 * KEPT {
            kept.drain(..kept.len() - KEPT);
        }
    }
    String::from_utf8_lossy(&kept).to_string()
}

/// One line of the tool's output: progress and warnings are shown; its last word is kept.
#[derive(Debug, Default)]
struct Heard {
    done: Option<Value>,
    error: Option<Refused>,
    warnings: Vec<String>,
}

impl Heard {
    fn line(&mut self, line: &str, progress: &mut dyn FnMut(&str)) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let text = |k: &str| plain(v[k].as_str().unwrap_or(""));
        match v["event"].as_str() {
            Some("stage") => {
                let detail = text("detail");
                let detail = detail.trim_end_matches('.');
                match v["percent"].as_u64() {
                    Some(p) => progress(&format!("{p:>3}%  {detail}")),
                    None => progress(detail),
                }
            }
            Some("warning") => self.warnings.push(text("message")),
            Some("error") => {
                let detail = text("detail");
                let why = if detail.is_empty() { text("message") } else { format!("{} ({detail})", text("message")) };
                self.error = Some(Refused { code: text("code"), why });
            }
            Some("done") => self.done = Some(v),
            _ => {}
        }
    }
}

/// Runs the tool to its end. Done means it said so and left with 0; anything else is its own reason.
fn run(mut cmd: Command, stop: Option<&Arc<AtomicBool>>, progress: &mut dyn FnMut(&str)) -> anyhow::Result<(Value, Vec<String>)> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("the Memory's backup tool did not start")?;
    let (out, err) = (child.stdout.take().context("its output")?, child.stderr.take().context("its errors")?);
    let errors = std::thread::spawn(move || tail_of(err));
    let ended = Arc::new(AtomicBool::new(false));
    let watcher = stop.map(|stop| interrupt_when_asked(child.id(), stop.clone(), ended.clone()));
    let mut heard = Heard::default();
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        heard.line(&line, progress);
    }
    ended.store(true, Ordering::SeqCst);
    if let Some(w) = watcher {
        let _ = w.join();
    }
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
        bail!("stopped, as you asked");
    }
    match (status.success(), heard.done, heard.error) {
        (true, Some(done), None) => Ok((done, heard.warnings)),
        (_, _, Some(refused)) => Err(refused.into()),
        _ => {
            let last = plain(errors.lines().rfind(|l| !l.trim().is_empty()).unwrap_or(""));
            if last.is_empty() { bail!("the Memory's backup tool ended early") } else { bail!("the Memory's backup tool ended early: {last}") }
        }
    }
}

/// Ctrl+C reaches the tool from the terminal by itself; a stop sent only to this program does not. The tool gets ten
/// seconds to end by itself, then is interrupted, so it clears its working files, then ended: a tool that hangs must
/// not keep the memory from being put back.
fn interrupt_when_asked(pid: u32, stop: Arc<AtomicBool>, ended: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    interrupt_after(pid, stop, ended, [("-INT", 10_000), ("-TERM", 20_000), ("-KILL", 25_000)])
}

/// Each signal once, that many milliseconds after the stop was asked for.
fn interrupt_after(pid: u32, stop: Arc<AtomicBool>, ended: Arc<AtomicBool>, steps: [(&'static str, u64); 3]) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut asked: Option<Instant> = None;
        let mut left = steps.into_iter().peekable();
        while !ended.load(Ordering::SeqCst) {
            if stop.load(Ordering::SeqCst) {
                let since = *asked.get_or_insert_with(Instant::now);
                if let Some((signal, _)) = left.next_if(|(_, ms)| since.elapsed() >= Duration::from_millis(*ms)) {
                    let _ = Command::new("kill").process_group(0).args([signal, &pid.to_string()]).status();
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })
}

/// The path as the person gave it, from the root. The tool refuses links and `..` itself.
fn full_path(p: &str) -> anyhow::Result<PathBuf> {
    if p.is_empty() {
        bail!("name a folder");
    }
    std::path::absolute(p).with_context(|| format!("{p} is not a path"))
}

/// A path to paste into a shell.
fn quoted(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "'\\''"))
}

fn step_done(report: &mut Report, warnings: Vec<String>) {
    report.notes.extend(warnings.into_iter().map(|w| format!("Note: {w}")));
}

/// Backs up the Memory into `folder`, or the folder chosen in the Editor's settings. A folder is set up as a backup
/// folder only when the person says it is new, so a missing drive is never mistaken for one.
pub fn backup(home: &Home, folder: Option<&str>, new: bool, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Report> {
    let m = Memory::here(home)?;
    let mut report = Report::default();
    let base = Part::Datalake.base_url(&m.config).context("the Memory store has no address")?;
    let folder = match folder {
        Some(f) => full_path(f)?,
        None => match client::get_settings(&base, client::datalake_secret(home, &m.config).as_deref()) {
            Answer::Ok(s) => match s.value("backup.destination").and_then(Value::as_str).filter(|f| !f.is_empty()) {
                Some(f) => full_path(f)?,
                None => bail!("no backup folder is chosen yet; name one: pioneer backup --new <folder>"),
            },
            _ => bail!("the Memory store does not answer, so its backup folder is not known; name one: pioneer backup <folder>"),
        },
    };
    if new {
        let mut c = m.tool(home);
        c.arg("init").arg("--dest").arg(&folder);
        m.folders(&mut c);
        run(c, None, progress)?;
        report.steps.push(Step::ok("Set up the backup folder", folder.display().to_string()));
    }
    let secrets = Secrets::load(home)?;
    let key = secrets.get("S3_DATALAKE_ACCESS_KEY").zip(secrets.get("S3_DATALAKE_SECRET_KEY"));
    let key = key.context("the Memory store's storage keys are not in ~/.pioneer/secrets")?;
    let (bucket, assets) = (m.config.datalake.bucket.clone(), m.config.datalake.assets_bucket());
    let mut c = m.tool(home);
    m.storage_env(&mut c, &bucket, &assets, key);
    c.args(["create", "--source", &bucket, "--assets-bucket", &assets, "--base-url", &base]).arg("--dest").arg(&folder);
    c.arg("--lock-file").arg(m.state.join(LOCK));
    m.folders(&mut c);
    let (done, warnings) = match run(c, None, progress) {
        Ok(x) => x,
        // The tool's word for a folder without its marker, as for a drive that is not there; its other refusals stand.
        Err(e) if e.downcast_ref::<Refused>().is_some_and(|r| r.code == "destination_unreachable") && !folder.join(MARKER).exists() => {
            report.failed = Some(format!(
                "{e:#}\nThis folder is not set up for backups. If a drive should be there, connect it. To start a new backup folder:\n  \
                 pioneer backup --new {}",
                quoted(&folder)
            ));
            return Ok(report);
        }
        Err(e) => return Err(e),
    };
    let snapshot = folder.join(plain(done["snapshot_id"].as_str().context("the backup tool named no backup")?));
    report.steps.push(Step::ok("Backed up your memory", size_words(done["size_bytes"].as_u64().unwrap_or(0))));
    step_done(&mut report, warnings);
    report.notes.push(format!("To bring it back:\n  pioneer restore {}", quoted(&snapshot)));
    report.notes.push("The backup is not encrypted, and leaves out your keys.".into());
    Ok(report)
}

/// Checks a backup's files against its own checksums. The tool gets no storage key: it needs none.
pub fn verify(home: &Home, snapshot: &str, deep: bool, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Report> {
    let m = Memory::here(home)?;
    let path = full_path(snapshot)?;
    let mut report = Report::default();
    let warnings = check(home, &m, &path, deep, None, progress)?;
    report.steps.push(Step::ok("The backup is whole", path.display().to_string()));
    step_done(&mut report, warnings);
    Ok(report)
}

fn check(
    home: &Home,
    m: &Memory,
    snapshot: &Path,
    deep: bool,
    stop: Option<&Arc<AtomicBool>>,
    progress: &mut dyn FnMut(&str),
) -> anyhow::Result<Vec<String>> {
    if !snapshot.join("MANIFEST.json").is_file() {
        bail!("{} is not a backup of a Memory", snapshot.display());
    }
    let mut c = m.tool(home);
    c.arg("verify").arg(snapshot);
    if deep {
        c.arg("--deep");
    }
    progress("Checking the backup's files");
    Ok(run(c, stop, progress)?.1)
}

/// Keeps backups and restores out for as long as the answer is held; refused while one runs. None: no Memory has run
/// on this machine yet.
pub(crate) fn hold(home: &Home, c: &Config) -> anyhow::Result<Option<std::fs::File>> {
    let state = c.data_dir(home, Part::Datalake.data_folder());
    if !state.is_dir() {
        return Ok(None);
    }
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(state.join(LOCK));
    let lock = lock.with_context(|| format!("cannot use {}", state.display()))?;
    if lock.try_lock().is_err() {
        bail!("a backup or a restore of your memory is running; try again when it is done. Nothing was changed");
    }
    Ok(Some(lock))
}

/// What restoring this backup means, for the person to agree to first.
pub fn restore_question(home: &Home, snapshot: &str) -> anyhow::Result<String> {
    let path = full_path(snapshot)?;
    let manifest = manifest(&path)?;
    Memory::here(home)?;
    Ok(format!(
        "Your memory goes back to the backup made {}. Chats saved to it since then will not be in it.\n\
         The memory you have now is kept on this machine beside it. The Memory is off while this runs.",
        plain(manifest["created_at"].as_str().unwrap_or("at an unknown time"))
    ))
}

fn manifest(snapshot: &Path) -> anyhow::Result<Value> {
    let text = std::fs::read_to_string(snapshot.join("MANIFEST.json"))
        .with_context(|| format!("{} is not a backup of a Memory", snapshot.display()))?;
    serde_json::from_str(&text).with_context(|| format!("the backup at {} is not readable", snapshot.display()))
}

/// Room for the loaded copy, estimated: the tables are kept compressed, and take about three times as much once
/// loaded; the files as much as they do now; 2 GB to spare.
fn room_needed(manifest: &Value, files: u64) -> u64 {
    let tables: u64 = manifest["tables"]
        .as_object()
        .map(|t| t.values().filter_map(|v| v["archive_bytes"].as_u64()).fold(0, u64::saturating_add))
        .unwrap_or(0);
    tables.saturating_mul(3).saturating_add(files).saturating_add(2_000_000_000)
}

fn tree_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .filter_map(|e| Some((e.path(), std::fs::symlink_metadata(e.path()).ok()?)))
        .map(|(p, m)| if m.is_dir() { tree_bytes(&p) } else { m.len() })
        .sum()
}

fn free_bytes(dir: &Path) -> Option<u64> {
    let out = Command::new("df").process_group(0).args(["--output=avail", "-B1", "--"]).arg(dir).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().nth(1)?.trim().parse().ok()
}

/// The new storage's name: the name in use now, less an earlier restore's ending, and the moment. Short enough that the
/// files' bucket beside it keeps the whole of it.
fn bucket_after(bucket: &str, stamp: &str) -> String {
    let base = match bucket.rsplit_once("-r") {
        Some((b, end)) if end.len() == 14 && end.bytes().all(|c| c.is_ascii_digit()) => b,
        _ => bucket,
    };
    let mut base: String = base.chars().take(56 - 2 - stamp.len()).collect();
    while base.ends_with('-') {
        base.pop();
    }
    format!("{base}-r{stamp}")
}

/// `<name>.<what>-<stamp>` beside a folder.
fn beside(dir: &Path, what: &str, stamp: &str) -> PathBuf {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("datalake");
    dir.with_file_name(format!("{name}.{what}-{stamp}"))
}

/// Puts the restored local folder in place of the one in use, which is kept as `old`.
fn change_over(state: &Path, new: &Path, old: &Path) -> anyhow::Result<()> {
    for f in LOCAL_KEYS {
        let from = state.join(f);
        if std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
            let key = std::fs::read(&from).with_context(|| format!("cannot carry over {f}"))?;
            write_private(&new.join(f), &key)?;
        }
    }
    std::fs::rename(state, old).with_context(|| format!("cannot move {}", state.display()))?;
    if let Err(e) = std::fs::rename(new, state) {
        std::fs::rename(old, state).context("cannot put the Memory's local folder back")?;
        return Err(e).with_context(|| format!("cannot move {}", new.display()));
    }
    Ok(())
}

/// Undoes `change_over`; does nothing when it never happened.
fn change_back(state: &Path, new: &Path, old: &Path) -> anyhow::Result<()> {
    if old.is_dir() {
        if state.exists() {
            std::fs::rename(state, new).with_context(|| format!("cannot move {}", state.display()))?;
        }
        std::fs::rename(old, state).with_context(|| format!("cannot move {}", old.display()))?;
    }
    Ok(())
}

/// Brings a backup back as this machine's memory.
pub fn restore(home: &Home, snapshot: &str, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Report> {
    let m = Memory::here(home)?;
    let snapshot = full_path(snapshot)?;
    let mut report = Report::default();

    // Ctrl+C, a closed terminal or a stop ends the restore through the same way back as a failure, so the
    // services are never left off.
    let stop = Arc::new(AtomicBool::new(false));
    for s in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(s, stop.clone())?;
    }

    // One at a time, and never under a backup that is reading the storage this stops.
    let lock = hold(home, &m.config)?;

    // Everything that can say no does so while the Memory still runs.
    let warnings = check(home, &m, &snapshot, false, Some(&stop), progress)?;
    report.steps.push(Step::ok("Checked the backup", snapshot.display().to_string()));
    step_done(&mut report, warnings);
    let files = snapshot.parent().map(|p| tree_bytes(&p.join("assets-pool"))).unwrap_or(0);
    let need = room_needed(&manifest(&snapshot)?, files);
    let free = free_bytes(&m.storage).context("cannot tell how much space is free for the restored memory. Nothing was changed")?;
    if free < need {
        bail!(
            "restoring needs about {} free beside the memory you have now, and {} is free. Nothing was changed",
            size_words(need),
            size_words(free)
        );
    }

    let stamp: String = crate::s3::amz_date(std::time::SystemTime::now()).chars().filter(char::is_ascii_digit).collect();
    let mut target = m.config.clone();
    target.datalake.bucket = bucket_after(&m.config.datalake.bucket, &stamp);
    target.datalake.assets_bucket = assets_bucket_for(&target.datalake.bucket);
    let (new_state, old_state) = (beside(&m.state, "restored", &stamp), beside(&m.state, "before", &stamp));

    // The restored folder's own lock too: after the change-over it is the one a backup takes.
    let new_lock = (|| {
        write_private(&new_state.join(LOCK), b"")?;
        let f = std::fs::File::open(new_state.join(LOCK))?;
        f.try_lock()?;
        anyhow::Ok(f)
    })()
    .with_context(|| format!("cannot make {}", new_state.display()))?;

    let result = load_and_change_over(home, &m, &target, &snapshot, (&new_state, &old_state), &stop, progress);
    let _ = std::fs::remove_file(actions::restore_key_file(home, &m.config));
    match result {
        Ok(done) => {
            report.steps.push(Step::ok("Loaded and checked your memory", ""));
            report.steps.push(Step::ok("Changed over to it", "the Memory is running"));
            report.notes.extend(left_out(&done, &m.state));
            report.notes.push("The memory you had before is still on this machine and still takes up space:".into());
            report.notes.push(format!("  storage      {} and {}", m.config.datalake.bucket, m.config.datalake.assets_bucket()));
            report.notes.push(format!("  local files  {}", old_state.display()));
        }
        Err(e) => {
            progress("Putting your memory back");
            let back = put_back(home, &m, &new_state, &old_state);
            let _ = std::fs::remove_dir_all(&new_state);
            report.steps.push(Step::bad("Restoring your memory", format!("{e:#}")));
            match back {
                Ok(()) => report.steps.push(Step::ok("Put your memory back as it was", "the Memory is running")),
                Err(e) => {
                    report.steps.push(Step::bad("Putting your memory back as it was", format!("{e:#}")));
                    let named = Config::load(home).map(|c| c.datalake.bucket).unwrap_or_else(|_| "nothing readable".into());
                    report.notes.push("Nothing was deleted. See Settings › Services.".into());
                    report.notes.push(format!("  your memory is in          {}", m.config.datalake.bucket));
                    report.notes.push(format!("  ~/.pioneer/config names    {named}"));
                }
            }
        }
    }
    drop((lock, new_lock));
    Ok(report)
}

fn stop_memory(c: &Config) -> anyhow::Result<()> {
    if Part::MemoryBuilder.here(c) {
        actions::service_action(Part::MemoryBuilder, "stop")?;
    }
    actions::service_action(Part::Datalake, "stop")
}

/// `verb`: start, or restart when some of it may still be running.
fn start_memory(c: &Config, verb: &str) -> anyhow::Result<()> {
    for p in [Part::Datalake, Part::MemoryBuilder].into_iter().filter(|p| p.here(c)) {
        actions::service_action(p, verb)?;
        if !wait_answers(p, p.base_url(c), None, 180) {
            bail!("{} did not answer after its start", p.title());
        }
    }
    Ok(())
}

/// What a restore left out of the backup for safety, and where it wrote what that was. An older memory reports less.
fn left_out(done: &Value, state: &Path) -> Vec<String> {
    let any = |review: &str, list: &str| done[review][list].as_array().is_some_and(|a| !a.is_empty());
    let mut notes: Vec<String> = Vec::new();
    if any("settings_review", "dropped_keys") {
        notes.push(
            "The backup's model services and backup folder were not taken over. Choose them again in Settings; what \
             they were is in:"
                .into(),
        );
        notes.push(format!("  {}", state.join("restored-settings-review.json").display()));
    }
    if any("embedding_columns_review", "dropped_columns") {
        notes.push(
            "The backup's extra embedding columns were not connected. Search by meaning uses the Embedder you choose in \
             Settings; what they were is in:"
                .into(),
        );
        notes.push(format!("  {}", state.join("restored-embedding-columns-review.json").display()));
    }
    notes
}

fn load_and_change_over(
    home: &Home,
    m: &Memory,
    target: &Config,
    snapshot: &Path,
    (new_state, old_state): (&Path, &Path),
    stop: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(&str),
) -> anyhow::Result<Value> {
    let go_on = || if stop.load(Ordering::SeqCst) { bail!("stopped, as you asked") } else { Ok(()) };
    let (bucket, assets) = (&target.datalake.bucket, &target.datalake.assets_bucket);
    go_on()?;
    progress("Stopping the Memory");
    stop_memory(&m.config)?;
    go_on()?;
    progress("Making new storage beside your memory");
    // An install updated by an older menu may still have a service file without room for a second memory.
    system::write_units(home, &m.config, &installed_list(home)?.0, Part::Datalake)?;
    system::systemctl(&["daemon-reload"])?;
    actions::make_bucket(home, target)?;
    go_on()?;

    // SeaweedFS again, without the key that made the buckets: the loading has a one-time key of its own, for the new
    // buckets only.
    let (access, secret) = (random_token(20)?, random_token(20)?);
    write_private(&actions::restore_key_file(home, target), format!("{access}:{secret}\n{bucket}\n{assets}\n").as_bytes())?;
    system::systemctl(&["start", "pioneer-seaweedfs.service"])?;
    actions::wait_catalog(target, &format!("{access}:{secret}"), Duration::from_secs(120))?;
    let mut c = m.tool(home);
    m.storage_env(&mut c, bucket, assets, (&access, &secret));
    c.arg("restore").arg(snapshot);
    c.args(["--target-bucket", bucket, "--target-assets-bucket", assets]).arg("--restore-state").arg(new_state);
    let (done, _) = run(c, Some(stop), progress)?;
    system::systemctl(&["stop", "pioneer-seaweedfs.service"])?;
    std::fs::remove_file(actions::restore_key_file(home, target)).context("cannot delete the one-time key")?;
    go_on()?;

    progress("Changing over to the restored memory");
    change_over(&m.state, new_state, old_state)?;
    target.save(home)?;
    start_memory(target, "start")?;
    Ok(done)
}

/// The memory as it was before the restore: its config, its local folder, its services. Each is tried whatever became
/// of the one before it, and everything that failed is said.
fn put_back(home: &Home, m: &Memory, new_state: &Path, old_state: &Path) -> anyhow::Result<()> {
    let stopped = stop_memory(&m.config);
    let folder = change_back(&m.state, new_state, old_state);
    let config = m.config.save(home);
    let started = start_memory(&m.config, if stopped.is_ok() { "start" } else { "restart" });
    // A stop that failed no longer matters once everything has started afresh.
    let stopped = if started.is_ok() { Ok(()) } else { stopped };
    let failed: Vec<String> = [stopped, folder, config, started].into_iter().filter_map(Result::err).map(|e| format!("{e:#}")).collect();
    if failed.is_empty() { Ok(()) } else { bail!("{}", failed.join("; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_restore_says_what_it_left_out_and_where_that_is() {
        let state = Path::new("/s");
        let said = |done: Value| left_out(&done, state).join("\n");
        assert_eq!(said(serde_json::json!({})), "", "an older memory reports neither");
        assert_eq!(
            said(serde_json::json!({"settings_review": null, "embedding_columns_review": {"dropped_columns": []}})),
            ""
        );
        let settings = said(serde_json::json!({"settings_review": {"dropped_keys": ["models.x"]}}));
        assert!(settings.contains("/s/restored-settings-review.json") && !settings.contains("embedding"), "{settings}");
        let columns = said(serde_json::json!({"embedding_columns_review": {"dropped_columns": ["embedder_1024"]}}));
        assert!(columns.contains("/s/restored-embedding-columns-review.json") && !columns.contains("backup folder"));
    }

    /// A Memory on this machine whose backup tool is a shell script.
    fn memory(script: &str) -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let mut c = Config::default();
        c.datalake.here = true;
        c.datalake.bucket = "pioneer-person".into();
        c.save(&home).unwrap();
        let mut s = Secrets::default();
        s.set("S3_DATALAKE_ACCESS_KEY", "the-access").unwrap();
        s.set("S3_DATALAKE_SECRET_KEY", "the-secret").unwrap();
        s.set("MODEL_KEY_OTHER", "never-this").unwrap();
        s.save(&home).unwrap();
        let py = home.part_bin("datalake").join(PYTHON);
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(home.part_bin("datalake").join(TOOL), "").unwrap();
        std::fs::write(&py, format!("#!/bin/sh\necho \"$@\" >> \"$HOME/calls\"\nenv >> \"$HOME/env\"\n{script}")).unwrap();
        std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(c.data_dir(&home, "datalake")).unwrap();
        (dir, home)
    }

    #[test]
    fn a_backup_hands_the_tool_its_own_keys_and_says_how_to_bring_it_back() {
        let (dir, home) = memory(
            r#"echo '{"event":"stage","stage":"tables","percent":40,"detail":"Archiving..."}'
echo '{"event":"done","snapshot_id":"2027-01-02","size_bytes":5000000,"tables":16}'"#,
        );
        let mut shown = Vec::new();
        let r = backup(&home, Some("/backups/it's here"), true, &mut |m| shown.push(m.to_string())).unwrap();
        assert!(r.all_ok(), "{r:?}");
        assert!(shown.contains(&" 40%  Archiving".to_string()));
        assert!(r.notes[0].ends_with(r"pioneer restore '/backups/it'\''s here/2027-01-02'"), "{:?}", r.notes);
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        let calls: Vec<&str> = calls.lines().collect();
        assert!(calls[0].contains(" init --dest /backups/it's here --state-dir "));
        assert!(calls[1].contains(" create --source pioneer-person --assets-bucket pioneer-person-assets "));
        assert!(calls[1].contains(&format!("--lock-file {}", dir.path().join(".pioneer/data/datalake/backup.lock").display())));
        let env = std::fs::read_to_string(dir.path().join("env")).unwrap();
        assert!(env.contains("S3_DATALAKE_SECRET_KEY=the-secret"));
        assert!(!env.contains("never-this") && !env.contains("CARGO"), "{env}");
    }

    #[test]
    fn a_folder_that_was_never_set_up_is_not_set_up_by_a_backup() {
        let (dir, home) = memory(r#"echo '{"event":"error","code":"destination_unreachable","message":"Not reachable."}'; exit 1"#);
        let r = backup(&home, Some("/backups/drive"), false, &mut |_| {}).unwrap();
        let why = r.failed.unwrap();
        assert!(why.starts_with("Not reachable.") && why.contains("pioneer backup --new '/backups/drive'"), "{why}");
        assert!(!std::fs::read_to_string(dir.path().join("calls")).unwrap().contains(" init "));
    }

    #[test]
    fn a_tool_that_ends_without_saying_done_has_failed() {
        let (_dir, home) = memory(r#"echo '{"event":"error","message":"Not completed.","detail":"no room"}'; exit 1"#);
        let e = run(Memory::here(&home).unwrap().tool(&home), None, &mut |_| {}).unwrap_err().to_string();
        assert_eq!(e, "Not completed. (no room)");
        let (_dir, home) = memory(r#"echo '{"event":"error","code":"invalid_destination","message":"Not there."}'; exit 1"#);
        let e = backup(&home, Some("/etc/x"), false, &mut |_| {}).unwrap_err().to_string();
        assert_eq!(e, "Not there.", "no advice to set up a folder that was refused");
        for script in ["exit 0", r#"echo '{"event":"done","snapshot_id":"x"}'; exit 3"#, "echo broken >&2; exit 1"] {
            let (_dir, home) = memory(script);
            let m = Memory::here(&home).unwrap();
            assert!(run(m.tool(&home), None, &mut |_| {}).is_err(), "{script}");
        }
    }

    #[test]
    fn a_tool_that_ignores_a_stop_is_ended() {
        let mut child = Command::new("sh").args(["-c", "trap '' INT TERM; echo up; while :; do sleep 0.05; done"]).stdout(Stdio::piped()).spawn().unwrap();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut String::new()).unwrap();
        let (stop, ended) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let w = interrupt_after(child.id(), stop, ended.clone(), [("-INT", 0), ("-TERM", 100), ("-KILL", 300)]);
        let status = child.wait().unwrap();
        ended.store(true, Ordering::SeqCst);
        w.join().unwrap();
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(9));
    }

    #[test]
    fn only_the_end_of_a_long_error_output_is_kept() {
        let mut long = vec![b'x'; 1_000_000];
        long.extend_from_slice(b"\nthe reason\n");
        let t = tail_of(&long[..]);
        assert!(t.len() <= 128 * 1024 && t.ends_with("\nthe reason\n"));
    }

    #[test]
    fn checking_a_backup_gives_the_tool_no_storage_key() {
        let (dir, home) = memory(r#"echo '{"event":"done","verified":true}'"#);
        assert!(verify(&home, dir.path().to_str().unwrap(), false, &mut |_| {}).is_err(), "not a backup");
        std::fs::write(dir.path().join("MANIFEST.json"), "{}").unwrap();
        assert!(verify(&home, dir.path().to_str().unwrap(), true, &mut |_| {}).unwrap().all_ok());
        assert!(!std::fs::read_to_string(dir.path().join("env")).unwrap().contains("S3_"));
        assert!(std::fs::read_to_string(dir.path().join("calls")).unwrap().trim_end().ends_with("--deep"));
    }

    #[test]
    fn a_memory_on_another_machine_says_where_to_run_it() {
        let (_dir, home) = memory("");
        let mut c = Config::load(&home).unwrap();
        c.datalake.here = false;
        c.datalake.address = "http://studio:8701".into();
        c.save(&home).unwrap();
        let e = Memory::here(&home).err().unwrap().to_string();
        assert!(e.contains("http://studio:8701") && e.contains("run this command there"));
    }

    #[test]
    fn a_restore_waits_for_a_running_backup_and_changes_nothing() {
        let (dir, home) = memory("exit 1");
        let held = std::fs::File::create(dir.path().join(".pioneer/data/datalake").join(LOCK)).unwrap();
        held.lock().unwrap();
        let before = std::fs::read(home.config()).unwrap();
        let e = restore(&home, "/backups/x", &mut |_| {}).unwrap_err().to_string();
        assert!(e.contains("is running"), "{e}");
        assert_eq!(std::fs::read(home.config()).unwrap(), before);
        assert!(!dir.path().join("calls").exists());
        crate::config::write_private(&home.installed_list(), b"not read").unwrap();
        let e = actions::update(&home, &mut |_| {}).unwrap_err().to_string();
        assert!(e.contains("is running"), "Update waits too: {e}");
        let e = actions::remove(&home, Part::Datalake, false).unwrap_err().to_string();
        assert!(e.contains("is running"), "and Remove: {e}");
        let e = actions::remove_everything(&home, true, true).unwrap_err().to_string();
        assert!(e.contains("is running") && home.root().is_dir(), "and removing everything: {e}");
    }

    #[test]
    fn each_restore_names_new_storage() {
        let one = bucket_after("pioneer-person", "20270102030405");
        assert_eq!(one, "pioneer-person-r20270102030405");
        assert_eq!(bucket_after(&one, "20270102030406"), "pioneer-person-r20270102030406");
        assert_eq!(bucket_after("pioneer-person-run", "20270102030405"), "pioneer-person-run-r20270102030405");
        let long = bucket_after(&"p".repeat(63), "20270102030405");
        assert_eq!(long.len(), 56);
        assert_eq!(assets_bucket_for(&long), format!("{long}-assets"));
    }

    #[test]
    fn the_local_folder_changes_over_with_its_keys_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("datalake");
        let (new, old) = (beside(&state, "restored", "1"), beside(&state, "before", "1"));
        for (d, text) in [(&state, "now"), (&new, "backup")] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("settings.json"), text).unwrap();
        }
        write_private(&state.join("settings-key"), b"key").unwrap();
        std::os::unix::fs::symlink("settings-key", state.join("ws-key")).unwrap();
        change_back(&state, &new, &old).unwrap();
        let read = |f: &str| std::fs::read_to_string(state.join(f)).unwrap();
        assert_eq!(read("settings.json"), "now", "nothing to undo");
        change_over(&state, &new, &old).unwrap();
        assert_eq!((read("settings.json").as_str(), read("settings-key").as_str()), ("backup", "key"));
        assert!(!state.join("ws-key").exists(), "a link is not carried over");
        assert_eq!(std::fs::metadata(state.join("settings-key")).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(old.is_dir() && !new.exists());
        change_back(&state, &new, &old).unwrap();
        assert_eq!(read("settings.json"), "now");
        assert!(!old.exists() && new.is_dir());
    }

    #[test]
    fn room_is_counted_for_the_tables_and_the_files() {
        let m = serde_json::json!({"tables": {"a": {"archive_bytes": 1000}, "b": {"present": false}}});
        assert_eq!(room_needed(&m, 500), 2_000_003_500);
        assert_eq!(plain("a\u{1b}[2Jb\n"), "a [2Jb");
    }
}
