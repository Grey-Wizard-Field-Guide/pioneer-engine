//! What the menu does: install, remove, update, the "reachable" switch, ports. Each returns the steps it
//! took, for the screen that shows what it did. The menu and the test mode call the same functions.

use crate::client;
use crate::config::{Config, readable_by_others};
use crate::parts::{ALL, Part};
use crate::paths::Home;
use crate::secrets::{self, Secrets, random_token};
use crate::system;
use crate::versions::{self, Machine, Mismatch, VersionList};
use anyhow::{Context, bail};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// `Some(true)` ✓, `Some(false)` ✗, `None` a plain line.
    pub ok: Option<bool>,
    pub label: String,
    pub detail: String,
    pub depth: u8,
}

impl Step {
    pub fn ok(label: impl Into<String>, detail: impl Into<String>) -> Step {
        Step { ok: Some(true), label: label.into(), detail: detail.into(), depth: 0 }
    }
    pub fn bad(label: impl Into<String>, detail: impl Into<String>) -> Step {
        Step { ok: Some(false), label: label.into(), detail: detail.into(), depth: 0 }
    }
    pub fn at(mut self, depth: u8) -> Step {
        self.depth = depth;
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub steps: Vec<Step>,
    /// Plain lines under the steps.
    pub notes: Vec<String>,
    /// It stopped before changing anything (the failure screens).
    pub failed: Option<String>,
}

impl Report {
    pub fn all_ok(&self) -> bool {
        self.failed.is_none() && self.steps.iter().all(|s| s.ok != Some(false))
    }
}

#[derive(Clone, Debug)]
pub struct InstallRequest {
    pub parts: Vec<Part>,
    /// Where the Datalake Service is, when it is not on this machine ("" for none).
    pub datalake_address: String,
    pub linger: bool,
}

/// The version list the menu works from: `~/.pioneer/release.toml`, put there by the install line.
pub fn installed_list(home: &Home) -> anyhow::Result<(VersionList, String)> {
    let path = home.installed_list();
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("no version list at {}", path.display()))?;
    Ok((VersionList::parse(&text)?, text))
}

fn stage_dir(home: &Home) -> std::path::PathBuf {
    home.root().join(".download")
}

/// Downloads every piece the parts need, checked against the version list, into a staging folder.
/// A mismatch deletes everything staged: nothing is installed.
fn download_all(
    home: &Home,
    list: &VersionList,
    pieces: &[&str],
    machine: &Machine,
    progress: &mut dyn FnMut(&str),
) -> anyhow::Result<()> {
    let stage = stage_dir(home);
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    for piece in pieces {
        progress(&format!("Downloading {piece} {}", list.parts.get(*piece).map(|p| p.version.as_str()).unwrap_or("")));
        if let Err(e) = versions::download_piece(list, piece, machine, &stage) {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(e);
        }
    }
    Ok(())
}

/// Pieces a release may leave out; an install of a list without them simply goes without.
const OPTIONAL_PIECES: [&str; 1] = ["modelmanager"];

/// The pieces an install of these parts brings, each once; uv too when one of them needs a Python environment
/// and this machine does not have the list's uv yet.
fn pieces_for(home: &Home, list: &VersionList, parts: &[Part]) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for p in parts {
        for x in p.pieces() {
            if OPTIONAL_PIECES.contains(x) && !list.parts.contains_key(*x) {
                continue;
            }
            if !v.contains(x) {
                v.push(x);
            }
        }
    }
    let needs_uv = v.iter().any(|x| list.parts.get(*x).is_some_and(|p| !p.uv_project.is_empty()));
    if needs_uv && list.parts.contains_key("uv") && !uv_current(home, list) {
        v.insert(0, "uv");
    }
    v
}

/// The piece's folder under `~/.pioneer/bin`, as the list names it.
fn folder_of(home: &Home, list: Option<&VersionList>, piece: &str) -> std::path::PathBuf {
    let name = list.and_then(|l| l.parts.get(piece)).map(|p| p.folder_name(piece).to_string());
    home.part_bin(&name.unwrap_or_else(|| piece.to_string()))
}

/// `~/.pioneer/bin/uv` is the list's version.
fn uv_current(home: &Home, list: &VersionList) -> bool {
    let Some(want) = list.parts.get("uv").map(|p| p.version.clone()) else { return false };
    std::process::Command::new(home.bin().join("uv"))
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).split_whitespace().nth(1) == Some(want.as_str()))
}

/// Where uv keeps the Python it fetches and its download cache: inside `~/.pioneer`, so Remove takes them too.
fn uv_python_dir(home: &Home) -> std::path::PathBuf {
    home.bin().join(".python")
}
fn uv_cache_dir(home: &Home) -> std::path::PathBuf {
    home.root().join("cache").join("uv")
}

/// Moves a staged piece into its folder under `~/.pioneer/bin`, replacing what was there, and links the
/// programs it names into `~/.pioneer/bin`.
fn place(home: &Home, list: &VersionList, piece: &str) -> anyhow::Result<()> {
    let from = stage_dir(home).join(piece);
    let to = folder_of(home, Some(list), piece);
    std::fs::create_dir_all(home.bin())?;
    let _ = std::fs::remove_dir_all(&to);
    std::fs::rename(&from, &to).with_context(|| format!("cannot place {piece}"))?;
    let folder = list.parts.get(piece).map(|p| p.folder_name(piece)).unwrap_or(piece);
    for l in list.parts.get(piece).map(|p| p.links.clone()).unwrap_or_default() {
        let name = l.rsplit('/').next().unwrap_or(&l).to_string();
        let link = home.bin().join(&name);
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(format!("{folder}/{l}"), &link)
            .with_context(|| format!("cannot link {}", link.display()))?;
    }
    Ok(())
}

/// Takes a piece out of `~/.pioneer/bin`: its folder and its links.
fn unplace(home: &Home, list: Option<&VersionList>, piece: &str) {
    let _ = std::fs::remove_dir_all(folder_of(home, list, piece));
    for l in list.and_then(|l| l.parts.get(piece)).map(|p| p.links.clone()).unwrap_or_default() {
        let _ = std::fs::remove_file(home.bin().join(l.rsplit('/').next().unwrap_or(&l)));
    }
}

/// Makes a placed piece's Python environment: `uv sync --frozen --project <folder>/<uv_project>`, from its
/// lock file only. Answers uv's own reason when it fails.
fn uv_sync(home: &Home, list: &VersionList, piece: &str) -> Result<(), String> {
    let Some(p) = list.parts.get(piece).filter(|p| !p.uv_project.is_empty()) else { return Ok(()) };
    let project = folder_of(home, Some(list), piece).join(&p.uv_project);
    // The Python is the release's own pin (its requires-python and .python-version): nothing of the
    // person's environment chooses another.
    let out = std::process::Command::new(home.bin().join("uv"))
        .env_remove("UV_PYTHON")
        .args(["sync", "--frozen", "--no-progress", "--project"])
        .arg(&project)
        .env("UV_PYTHON_INSTALL_DIR", uv_python_dir(home))
        .env("UV_CACHE_DIR", uv_cache_dir(home))
        .env_remove("VIRTUAL_ENV")
        .env_remove("UV_PROJECT_ENVIRONMENT")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("uv could not be run: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    // uv's first error line says what failed; its last says why.
    let first = lines.iter().find(|l| l.starts_with("error")).copied().unwrap_or("");
    let last = lines.last().copied().unwrap_or("uv sync failed");
    let why = if first.is_empty() || first == last { last.to_string() } else { format!("{first} {last}") };
    Err(why.trim_start_matches("error: ").to_string())
}

/// The plain reason a part's own programs were not set up: a download, or something else.
fn uv_failure(piece: &str, why: &str) -> String {
    let what = piece_owner(piece);
    let lower = why.to_ascii_lowercase();
    if ["fetch", "download", "connect", "dns", "network", "timed out", "request failed", "proxy"].iter().any(|w| lower.contains(w)) {
        format!("{what} programs could not be downloaded. Nothing was started; try again when this machine reaches the internet.")
    } else {
        format!("{what} programs could not be set up ({why}). Nothing was started.")
    }
}

fn make_private_dir(p: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(p)?;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Waits until a part answers its own call (or, for SeaweedFS, its port takes a connection).
pub(crate) fn wait_answers(part: Part, url: Option<String>, port: Option<u16>, secs: u64) -> bool {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        let ok = match (&url, port) {
            (Some(u), _) => client::part_answers(part, u),
            (None, Some(p)) => std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
                Duration::from_millis(500),
            )
            .is_ok(),
            _ => true,
        };
        if ok {
            return true;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    false
}

pub fn check_secrets_private(home: &Home) -> anyhow::Result<()> {
    if home.secrets().exists() && readable_by_others(&home.secrets())? {
        bail!(
            "{} can be read by others; make it yours only (chmod 600) before starting a service",
            home.secrets().display()
        );
    }
    Ok(())
}

pub fn install(
    home: &Home,
    req: &InstallRequest,
    progress: &mut dyn FnMut(&str),
) -> anyhow::Result<Report> {
    // Never under a backup or a restore: this stops the storage they are using.
    let _held = crate::backup::hold(home, &Config::load(home)?)?;
    let (list, list_text) = installed_list(home)?;
    let mut report = Report::default();
    let machine = Machine::this();

    // 1. This machine.
    if machine.os != "linux" {
        report.steps.push(Step::bad("Checked this machine", machine.describe()));
        report.failed = Some("Pioneer runs on Linux only.".into());
        return Ok(report);
    }
    if let Err(e) = system::user_manager_ok() {
        report.steps.push(Step::bad("Checked this machine", machine.describe()));
        report.failed = Some(format!("Your own background services cannot be started here: {e}"));
        return Ok(report);
    }
    report.steps.push(Step::ok("Checked this machine", machine.describe()));

    // 2. A part that needs the Datalake Service reaches it before downloading anything.
    let mut config = Config::load(home)?;
    let datalake_here_after = config.datalake.here || req.parts.contains(&Part::Datalake);
    let address = crate::parts::normalize_address(&req.datalake_address, config.datalake.port);
    if !datalake_here_after && req.parts.iter().any(|p| p.needs_datalake()) && !address.is_empty() {
        if !client::reaches(&address) {
            report.steps.push(Step::bad("Reached the Memory store", address.clone()));
            report.failed = Some(format!(
                "No Memory store answers at {}. Nothing was downloaded.",
                address.trim_start_matches("http://")
            ));
            return Ok(report);
        }
        report.steps.push(Step::ok("Reached the Memory store", address.trim_start_matches("http://")));
    }
    if !datalake_here_after && req.parts.iter().any(|p| p.requires_datalake()) && address.is_empty() {
        report.failed = Some("The Memory builder needs a Memory store: give its address.".into());
        return Ok(report);
    }

    // 3. Download and check everything first.
    let pieces = pieces_for(home, &list, &req.parts);
    match download_all(home, &list, &pieces, &machine, progress) {
        Ok(()) => report
            .steps
            .push(Step::ok(format!("Downloaded Pioneer {}", list.release), "checksums match")),
        Err(e) => {
            report.steps.push(Step::bad(format!("Downloading Pioneer {}", list.release), ""));
            report.failed = Some(match e.downcast_ref::<Mismatch>() {
                Some(m) => format!(
                    "{} download does not match the checksum in the version list. Nothing was installed, and nothing was started.",
                    piece_owner(&m.piece)
                ),
                None => format!("{e:#}. Nothing was installed, and nothing was started."),
            });
            return Ok(report);
        }
    }

    // 3b. Put the programs in place and make their Python environments (uv sync --frozen, from each lock
    // file). A failure takes out what this install put in: nothing is written, nothing is started.
    make_private_dir(&home.root())?;
    let present: Vec<&str> =
        pieces.iter().copied().filter(|p| folder_of(home, Some(&list), p).exists()).collect();
    for piece in &pieces {
        place(home, &list, piece)?;
    }
    let _ = std::fs::remove_dir_all(stage_dir(home));
    let python: Vec<&str> = pieces
        .iter()
        .copied()
        .filter(|p| list.parts.get(*p).is_some_and(|x| !x.uv_project.is_empty()))
        .collect();
    for piece in &python {
        progress(&format!("Setting up {} programs", piece_owner(piece).to_lowercase()));
        if let Err(why) = uv_sync(home, &list, piece) {
            for p in pieces.iter().filter(|p| !present.contains(p)) {
                unplace(home, Some(&list), p);
            }
            report.steps.push(Step::bad("Setting up the programs", ""));
            report.failed = Some(uv_failure(piece, &why));
            return Ok(report);
        }
    }
    if !python.is_empty() {
        report.steps.push(Step::ok("Set up the programs", ""));
    }

    // 4. Write ~/.pioneer.
    progress("Writing ~/.pioneer");
    for p in &req.parts {
        p.set_here(&mut config, true);
        p.set_address(&mut config, String::new());
    }
    if !config.datalake.here {
        config.datalake.address = address.clone();
    }
    if config.datalake.here {
        // One bucket per person; kept as it is once written.
        if config.datalake.bucket.is_empty() {
            config.datalake.bucket = crate::config::bucket_for(&person());
        }
        if config.datalake.namespace.is_empty() {
            config.datalake.namespace = crate::config::NAMESPACE.into();
        }
        if config.datalake.assets_bucket.is_empty() {
            config.datalake.assets_bucket = config.datalake.assets_bucket();
        }
    }
    config.save(home)?;
    let mut secrets = Secrets::load(home)?;
    if config.datalake.here {
        // One storage identity per consumer, each scoped to the bucket in SeaweedFS's identity file.
        for (_, access, secret) in secrets::STORAGE_IDENTITIES {
            if !secrets.is_set(access) || !secrets.is_set(secret) {
                secrets.set(access, &random_token(20)?)?;
                secrets.set(secret, &random_token(20)?)?;
            }
        }
        for old in secrets::OLD_SHARED {
            secrets.remove(old);
        }
    }
    secrets.save(home)?;
    check_secrets_private(home)?;
    make_private_dir(&home.expand(&config.data))?;
    for p in &req.parts {
        make_private_dir(&config.data_dir(home, p.data_folder()))?;
        if *p == Part::Datalake {
            make_private_dir(&config.data_dir(home, "seaweedfs"))?;
        }
    }
    crate::config::write_private(&home.installed_list(), list_text.as_bytes())?;
    for p in &req.parts {
        system::write_units(home, &config, &list, *p)?;
    }
    report.steps.push(Step::ok("Wrote ~/.pioneer", "only you can read it"));

    // 5. Start.
    progress("Starting");
    system::systemctl(&["daemon-reload"])?;
    let mut started = vec![Step::ok("Started", "")];
    if req.parts.contains(&Part::Datalake) {
        progress("Making your memory's storage");
        report.steps.push(buckets_step(home, &config));
    }
    for p in ALL.iter().filter(|p| req.parts.contains(p)) {
        let units: Vec<&str> = p.units().to_vec();
        let mut args = vec!["enable", "--now"];
        args.extend(units.iter().copied());
        let start = system::systemctl(&args);
        let answers = start.is_ok() && wait_answers(*p, p.base_url(&config), None, 60);
        let mut step = if answers {
            // The Memory Builder Service answers at once and says where it is (waiting for the Datalake
            // Service, loading the tools): shown beside its address.
            let status = (*p == Part::MemoryBuilder)
                .then(|| p.base_url(&config).and_then(|u| client::health_status(&u)))
                .flatten()
                .filter(|s| !s.is_empty() && s != "running");
            match status {
                Some(s) => Step::ok(p.label(), format!("{} · {s}", p.shown_address(&config))),
                None => Step::ok(p.label(), p.shown_address(&config)),
            }
        } else {
            Step::bad(p.label(), "did not start; see Settings › Services")
        };
        step.depth = 1;
        started.push(step);
        if *p == Part::Datalake {
            let s3 = config.seaweedfs.s3_port;
            let ok = wait_answers(*p, None, Some(s3), 30);
            started.push(if ok {
                Step::ok("SeaweedFS", format!("127.0.0.1:{s3}")).at(2)
            } else {
                Step::bad("SeaweedFS", "did not start; see Settings › Services").at(2)
            });
        }
    }
    if started.iter().any(|s| s.ok == Some(false)) {
        started[0].ok = Some(false);
    }
    report.steps.extend(started);

    // 6. After logout.
    if req.linger {
        match system::set_lingering(true) {
            Ok(()) => report.steps.push(Step::ok("Keeps running after you log out", "")),
            Err(e) => report.steps.push(Step::bad("Keeps running after you log out", e.to_string())),
        }
    }

    // 7. What next: the Editor.
    if req.parts.contains(&Part::Gateway) {
        report.notes.extend(open_editor(home, Duration::from_secs(5)));
        if !on_path("xdg-dbus-proxy") {
            report.notes.push(DBUS_PROXY_NOTE.into());
        }
    }
    if req.parts == [Part::Datalake] {
        report.notes.push(format!(
            "Your other machines reach it at {}:{} · Install asks for it there",
            crate::parts::hostname(),
            config.datalake.port
        ));
        if !config.datalake.reachable {
            report.notes.push(
                "Turn on Settings › Services › the Datalake Service › Reachable from your other machines first."
                    .into(),
            );
        }
    }
    report.notes.push(if config.datalake.here || !config.datalake.address.is_empty() {
        "Next: Settings › Model services, to connect the model services your memory uses.".into()
    } else {
        "Next: Install › Memory store, here or on another machine, to save your chats.".into()
    });
    Ok(report)
}

/// The person installing: their login name.
fn person() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .or_else(|| {
            std::process::Command::new("id")
                .arg("-un")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .unwrap_or_default()
}

fn piece_owner(piece: &str) -> String {
    match piece {
        "uv" => "uv's".into(),
        "gateway" | "node" | "memory_client" => "The Editor's".into(),
        "datalake" | "seaweedfs" | "seaweedfs_worker" => "The Memory store's".into(),
        "memory_builder" => "The Memory builder's".into(),
        "pioneer" => "The menu's".into(),
        other => format!("{other}'s"),
    }
}

/// Shown after an Editor install when `xdg-dbus-proxy` is missing. Optional: the proxy routes an agent's keyring
/// requests while the Editor's file protection is on; without it, a keyring sign-in may fail.
pub const DBUS_PROXY_NOTE: &str = "Optional: install xdg-dbus-proxy (sudo apt install xdg-dbus-proxy) if you turn on \
     the Editor's file protection and use an agent signed in through your desktop keyring.";

/// A program of that name is on PATH.
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// The Editor's address on this machine; none when the Editor isn't installed here.
pub fn editor_address(home: &Home) -> Option<String> {
    let c = Config::load(home).ok()?;
    Part::Gateway.here(&c).then(|| format!("http://127.0.0.1:{}", Part::Gateway.port(&c)))
}

/// Something answers at an `http://127.0.0.1:<port>` address.
fn answers(address: &str) -> bool {
    address
        .strip_prefix("http://")
        .and_then(|a| a.parse().ok())
        .is_some_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(800)).is_ok())
}

/// Opens the Editor: in the browser when there is a desktop, otherwise the address to open. Waits up to `wait` for
/// a just-started Editor to answer. The lines say what happened.
pub fn open_editor(home: &Home, wait: Duration) -> Vec<String> {
    let Some(address) = editor_address(home) else {
        return vec!["The Editor isn't installed on this machine: Install › Editor.".into()];
    };
    let deadline = Instant::now() + wait;
    while !answers(&address) {
        if Instant::now() >= deadline {
            return vec![
                format!("The Editor isn't answering at {address}."),
                "Start it in Settings › Services › Editor.".into(),
            ];
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let open = format!("Open the Editor: {address}");
    if open_in_browser(&address) {
        return vec!["Opened the Editor in your browser.".into(), open];
    }
    let port = address.rsplit(':').next().unwrap_or_default();
    vec![
        open,
        format!("From another computer: ssh -L <any free port>:127.0.0.1:{port} <this machine>, then http://127.0.0.1:<that port>"),
    ]
}

/// Opens an address in the browser when there is a desktop.
fn open_in_browser(address: &str) -> bool {
    let desktop = std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some();
    desktop
        && std::process::Command::new("xdg-open")
            .arg(address)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
}

/// Removes one part: stops it, deletes its programs and service files; its data stays unless asked.
pub fn remove(home: &Home, part: Part, delete_data: bool) -> anyhow::Result<Report> {
    // Never under a backup or a restore: this stops the storage they are using.
    let _held = if part == Part::Datalake { crate::backup::hold(home, &Config::load(home)?)? } else { None };
    let mut report = Report::default();
    let mut config = Config::load(home)?;
    // The projects' services the Gateway Service started go first, while it still runs: stopped, and those
    // that start on their own disabled. Their unit files live in the Gateway's data and go with it.
    if part == Part::Gateway {
        let svc = system::project_service_units(config.gateway.port);
        if !svc.is_empty() {
            let mut a = vec!["disable", "--now"];
            a.extend(svc.iter().map(String::as_str));
            let _ = system::systemctl(&a);
            let mut a = vec!["reset-failed"];
            a.extend(svc.iter().map(String::as_str));
            let _ = system::systemctl(&a);
            report.steps.push(Step::ok("Stopped your projects' services", format!("{} of them", svc.len())));
        }
    }
    // The local models come with the Memory store and go with it, while their program is still here: their
    // service and key always; their downloaded files only when the data goes too.
    // The speech model is the Model Manager's too: its files go only with the data, and dictation that used them
    // is turned off.
    let mut restart_gateway = false;
    if part == Part::Datalake && crate::localmodels::program(home).is_some() {
        if delete_data {
            report.steps.extend(crate::localmodels::delete(home).steps);
            if crate::dictation::on_disk(home) {
                report.steps.push(crate::dictation::remove_files(home));
            }
            if config.dictation.as_ref().is_some_and(|d| d.kind == "local") {
                config.dictation = None;
                restart_gateway = true;
                report.steps.push(Step::ok("Dictation: off", "its model was deleted"));
            }
        } else {
            crate::localmodels::forget(home);
        }
    }
    // Dictation is the Editor's: it goes with the Gateway Service.
    if part == Part::Gateway {
        config.dictation = None;
    }
    let mut args = vec!["disable", "--now"];
    args.extend(part.units().iter().rev().copied());
    let _ = system::systemctl(&args);
    system::remove_units(home, part);
    let _ = system::systemctl(&["daemon-reload"]);
    let list = installed_list(home).ok().map(|(l, _)| l);
    for piece in part.pieces() {
        unplace(home, list.as_ref(), piece);
    }
    part.set_here(&mut config, false);
    // uv and the Python it fetched go with the last part that needed them.
    if !Part::Datalake.here(&config) && !Part::MemoryBuilder.here(&config) {
        unplace(home, list.as_ref(), "uv");
        let _ = std::fs::remove_dir_all(uv_python_dir(home));
        let _ = std::fs::remove_dir_all(uv_cache_dir(home));
    }
    // The agent adapters the Gateway Service fetched with npx go with it; the rest of npm's cache is the person's.
    if part == Part::Gateway {
        let n = remove_adapter_downloads(home);
        if n > 0 {
            report.steps.push(Step::ok("Removed the agents' adapters", format!("{n} kept by npx in ~/.npm/_npx")));
        }
        remove_gateway_cache(&config.data_dir(home, "cache"));
    }
    let mut data_folders = vec![part.data_folder()];
    if part == Part::Datalake {
        data_folders.push("seaweedfs");
    }
    if delete_data {
        for f in &data_folders {
            let _ = std::fs::remove_dir_all(config.data_dir(home, f));
        }
    }
    if Config::exists(home) {
        config.save(home)?;
    }
    if restart_gateway {
        crate::dictation::restart_gateway(&config, &mut report);
    }
    report.steps.push(Step::ok(
        format!("Removed {}", part.name()),
        if delete_data { "its data is deleted" } else { "its data is kept" },
    ));
    Ok(report)
}

/// Removes what the Gateway Service keeps in `<data>/cache`: the agents' build files (`s`), each project's shared
/// build cache (`p`) with its empty home and settings, and its build helpers (`shims`). It makes them again when it
/// needs them. Anything else there stays, and so does a `cache` that is a link.
fn remove_gateway_cache(cache: &std::path::Path) {
    if !std::fs::symlink_metadata(cache).is_ok_and(|m| m.is_dir()) {
        return;
    }
    for f in ["s", "p", "empty-home", "shims"] {
        let _ = std::fs::remove_dir_all(cache.join(f));
    }
    let _ = std::fs::remove_file(cache.join("empty-sccache.conf"));
    let _ = std::fs::remove_dir(cache);
}

/// The packages the Gateway Service runs with `npx -y`: the agents' ACP adapters.
const ADAPTER_SCOPE: &str = "@agentclientprotocol/";

/// Removes the folders npx keeps under `~/.npm/_npx/<hash>/` whose package.json asks for the agents' adapters
/// and nothing else. A folder that holds anything more, or that cannot be read, is left alone. Returns how many
/// went.
fn remove_adapter_downloads(home: &Home) -> usize {
    let Ok(dirs) = std::fs::read_dir(home.home.join(".npm/_npx")) else { return 0 };
    let mut removed = 0;
    for d in dirs.flatten() {
        let Ok(text) = std::fs::read_to_string(d.path().join("package.json")) else { continue };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let Some(deps) = json.get("dependencies").and_then(|v| v.as_object()) else { continue };
        if !deps.is_empty()
            && deps.keys().all(|k| k.starts_with(ADAPTER_SCOPE))
            && std::fs::remove_dir_all(d.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// Removes every part on this machine; with `remove_root`, `~/.pioneer` goes too (and the menu's link).
pub fn remove_everything(home: &Home, delete_data: bool, remove_root: bool) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let config = Config::load(home)?;
    // Asked before the first part goes; removing the Memory store takes the lock itself.
    drop(crate::backup::hold(home, &config)?);
    for p in ALL {
        if p.here(&config) {
            report.steps.extend(remove(home, p, delete_data)?.steps);
        }
    }
    if remove_root {
        std::fs::remove_dir_all(home.root()).with_context(|| format!("cannot remove {}", home.root().display()))?;
        let link = home.local_bin().join("pioneer");
        if std::fs::read_link(&link).is_ok_and(|t| t.starts_with(home.root())) {
            let _ = std::fs::remove_file(&link);
        }
        report.steps.push(Step::ok("Removed ~/.pioneer", "everything, its data too"));
    }
    Ok(report)
}

/// The "Reachable from your other machines" switch: writes the bootstrap file and restarts the service.
pub fn set_reachable(home: &Home, part: Part, on: bool) -> anyhow::Result<Report> {
    let mut config = Config::load(home)?;
    part.set_reachable(&mut config, on);
    config.save(home)?;
    let mut report = Report::default();
    match system::systemctl(&["restart", part.unit()]) {
        Ok(_) => report.steps.push(Step::ok(
            format!("Restarted {}", part.service_name()),
            if on {
                format!("reachable at {}", part.shown_address(&config))
            } else {
                "this machine only".to_string()
            },
        )),
        Err(e) => report.steps.push(Step::bad(format!("Restarting {}", part.service_name()), e.to_string())),
    }
    Ok(report)
}

/// The ports the menu can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PortOf {
    Part(Part),
    SeaweedS3,
    SeaweedCatalog,
    SeaweedAdmin,
}

impl PortOf {
    pub fn get(self, c: &Config) -> u16 {
        match self {
            PortOf::Part(p) => p.port(c),
            PortOf::SeaweedS3 => c.seaweedfs.s3_port,
            PortOf::SeaweedCatalog => c.seaweedfs.catalog_port,
            PortOf::SeaweedAdmin => c.seaweedfs.admin_port,
        }
    }
    fn set(self, c: &mut Config, v: u16) {
        match self {
            PortOf::Part(p) => p.set_port(c, v),
            PortOf::SeaweedS3 => c.seaweedfs.s3_port = v,
            PortOf::SeaweedCatalog => c.seaweedfs.catalog_port = v,
            PortOf::SeaweedAdmin => c.seaweedfs.admin_port = v,
        }
    }
}

/// Changes one port; that service (and the Datalake Service, for SeaweedFS's) restarts.
pub fn set_port(home: &Home, which: PortOf, port: u16) -> anyhow::Result<Report> {
    if port < 1024 {
        bail!("{port} is below 1024; choose 1024 to 65535");
    }
    let mut config = Config::load(home)?;
    which.set(&mut config, port);
    config.check_service_pool()?;
    config.save(home)?;
    let mut report = Report::default();
    let part = match which {
        PortOf::Part(p) => p,
        _ => Part::Datalake,
    };
    if part.here(&config) {
        let (list, _) = installed_list(home)?;
        system::write_units(home, &config, &list, part)?;
        system::systemctl(&["daemon-reload"])?;
        let units: Vec<&str> = match which {
            PortOf::Part(p) => vec![p.unit()],
            _ => part.units().to_vec(),
        };
        let mut args = vec!["restart"];
        args.extend(units);
        match system::systemctl(&args) {
            Ok(_) => report.steps.push(Step::ok(format!("Restarted {}", part.name()), format!("port {port}"))),
            Err(e) => report.steps.push(Step::bad(format!("Restarting {}", part.name()), e.to_string())),
        }
    }
    Ok(report)
}

/// Start, Stop or Restart one part's services.
pub fn service_action(part: Part, verb: &str) -> anyhow::Result<()> {
    let mut args = vec![verb];
    if verb == "stop" {
        args.extend(part.units().iter().rev().copied());
    } else {
        // A unit systemd stopped restarting (the worker after three crashes) starts again only once its count
        // is cleared: starting it from the menu is the person's say-so.
        let mut reset = vec!["reset-failed"];
        reset.extend(part.units().iter().copied());
        let _ = system::systemctl(&reset);
        args.extend(part.units().iter().copied());
    }
    system::systemctl(&args).map(|_| ())
}

/// Whether SeaweedFS's service file was written before its storage settings were: too few volumes for the memory's
/// files, and usage statistics sent to its makers.
fn storage_file_is_old(home: &Home) -> bool {
    std::fs::read_to_string(home.units().join("pioneer-seaweedfs.service"))
        .is_ok_and(|t| !t.contains(system::SEAWEEDFS_VOLUMES) || !t.contains(system::SEAWEEDFS_NO_REPORTS))
}

/// An earlier menu wrote SeaweedFS's service file without its storage settings, and an update writes that file with
/// the menu it started from. So the menu brings it up to date when it opens, and restarts the memory if it runs.
/// Left for the next time while a backup or a restore is using the storage.
pub fn repair_storage(home: &Home, progress: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    if !storage_file_is_old(home) {
        return Ok(());
    }
    let config = Config::load(home)?;
    if !config.datalake.here {
        return Ok(());
    }
    let Ok(_held) = crate::backup::hold(home, &config) else { return Ok(()) };
    progress("Updating your memory's storage settings. The memory restarts once");
    system::write_units(home, &config, &installed_list(home)?.0, Part::Datalake)?;
    system::systemctl(&["daemon-reload"])?;
    // One job for them all, and only for those that run: systemd finishes it even if this program is closed.
    let mut args = vec!["try-restart"];
    args.extend(Part::Datalake.units());
    system::systemctl(&args).map(|_| ())
}

/// The newest version list, from the address the installed one names.
pub fn latest_list(home: &Home) -> anyhow::Result<(VersionList, String)> {
    let (installed, _) = installed_list(home)?;
    if installed.latest.is_empty() {
        return Ok(installed_list(home)?);
    }
    versions::read_list(&installed.latest)
}

/// Update everything on this machine to the newest list's tested set. The settings and programs are
/// saved first; if anything does not start, the previous versions and settings are put back.
pub fn update(home: &Home, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Report> {
    // Never under a backup or a restore: this stops the storage they are using.
    let _held = crate::backup::hold(home, &Config::load(home)?)?;
    let mut report = Report::default();
    let (old_list, old_text) = installed_list(home)?;
    let (new_list, new_text) = latest_list(home)?;
    let mut config = Config::load(home)?;
    let here: Vec<Part> = ALL.iter().copied().filter(|p| p.here(&config)).collect();
    let machine = Machine::this();

    // Snapshot first.
    let prev = home.previous();
    let _ = std::fs::remove_dir_all(&prev);
    make_private_dir(&prev)?;
    for f in ["config", "secrets", "release.toml"] {
        let from = home.root().join(f);
        if from.exists() {
            std::fs::copy(&from, prev.join(f))?;
        }
    }
    report.steps.push(Step::ok("Saved your settings", "a snapshot, first"));

    let mut pieces: Vec<&str> = pieces_for(home, &new_list, &here);
    if new_list.parts.contains_key("pioneer") {
        pieces.push("pioneer");
    }
    if let Err(e) = download_all(home, &new_list, &pieces, &machine, progress) {
        report.steps.push(Step::bad(format!("Downloading {}", new_list.release), ""));
        report.failed = Some(match e.downcast_ref::<Mismatch>() {
            Some(m) => format!(
                "{} download does not match the checksum in the version list. Nothing changed.",
                piece_owner(&m.piece)
            ),
            None => format!("{e:#}. Nothing changed."),
        });
        let _ = std::fs::remove_dir_all(&prev);
        return Ok(report);
    }
    report.steps.push(Step::ok(format!("Downloaded {}", new_list.release), "checksums match"));

    // Stop, swap, start.
    for p in &here {
        let _ = service_action(*p, "stop");
    }
    for piece in &pieces {
        if *piece == "pioneer" {
            continue;
        }
        let cur = folder_of(home, Some(&old_list), piece);
        if cur.exists() {
            std::fs::rename(&cur, prev.join(format!("bin-{piece}")))?;
        }
        place(home, &new_list, piece)?;
    }
    // The new programs' Python environments, from their lock files; a failure puts the previous ones back.
    let mut env_failed: Option<(Part, String)> = None;
    for piece in &pieces {
        if let Err(why) = uv_sync(home, &new_list, piece) {
            let part = match *piece {
                "memory_builder" => Part::MemoryBuilder,
                "memory_client" => Part::Gateway,
                _ => Part::Datalake,
            };
            env_failed = Some((part, uv_failure(piece, &why)));
            break;
        }
    }
    // The files' bucket (new in 0.1.0): written into the config and made if missing, so an earlier install
    // gets it on its first update.
    if config.datalake.here && config.datalake.assets_bucket.is_empty() && !config.datalake.bucket.is_empty() {
        config.datalake.assets_bucket = config.datalake.assets_bucket();
        config.save(home)?;
    }
    for p in &here {
        system::write_units(home, &config, &new_list, *p)?;
    }
    system::systemctl(&["daemon-reload"])?;
    if env_failed.is_none() && config.datalake.here && !config.datalake.bucket.is_empty() {
        progress("Making your memory's storage");
        report.steps.push(buckets_step(home, &config));
    }
    let mut failed: Option<Part> = env_failed.as_ref().map(|(p, _)| *p);
    if let Some((_, why)) = &env_failed {
        report.notes.push(why.clone());
    }
    let mut started = vec![Step::ok("Updated and restarted", "")];
    for p in here.iter().filter(|_| env_failed.is_none()) {
        let ok = service_action(*p, "start").is_ok() && wait_answers(*p, p.base_url(&config), None, 60);
        started.push(if ok { Step::ok(p.label(), "running").at(1) } else { Step::bad(p.label(), "did not start").at(1) });
        if !ok && failed.is_none() {
            failed = Some(*p);
        }
    }
    if let Some(bad) = failed {
        // Put the previous versions back, with the settings as they were.
        for p in &here {
            let _ = service_action(*p, "stop");
        }
        for piece in &pieces {
            let saved = prev.join(format!("bin-{piece}"));
            if saved.exists() {
                let _ = std::fs::remove_dir_all(folder_of(home, Some(&new_list), piece));
                std::fs::rename(&saved, folder_of(home, Some(&old_list), piece))?;
            }
        }
        for f in ["config", "secrets"] {
            if prev.join(f).exists() {
                std::fs::copy(prev.join(f), home.root().join(f))?;
            }
        }
        crate::config::write_private(&home.installed_list(), old_text.as_bytes())?;
        for p in &here {
            system::write_units(home, &config, &old_list, *p)?;
        }
        system::systemctl(&["daemon-reload"])?;
        let back = here.iter().all(|p| service_action(*p, "start").is_ok() && wait_answers(*p, p.base_url(&config), None, 60));
        report.steps.push(Step::bad(format!("{} did not start on {}", bad.name(), new_list.release), ""));
        report.steps.push(Step::ok(
            format!("Put {} back, with your settings", old_list.release),
            if back { "running" } else { "check Settings › Services" },
        ));
        report.notes.push(format!("This machine is on {}, as before.", old_list.release));
        report.notes.push(format!("Its last log lines are in Settings › Services › {}.", bad.service_name()));
        let _ = std::fs::remove_dir_all(stage_dir(home));
        let _ = std::fs::remove_dir_all(&prev);
        return Ok(report);
    }
    report.steps.extend(started);
    // The menu itself last: replacing the running program's file is safe on Linux.
    if pieces.contains(&"pioneer") {
        let staged = stage_dir(home).join("pioneer").join(&new_list.parts["pioneer"].program);
        if staged.exists() {
            let _ = std::fs::rename(&staged, home.bin().join("pioneer"));
        }
    }
    let _ = std::fs::remove_dir_all(stage_dir(home));
    crate::config::write_private(&home.installed_list(), new_text.as_bytes())?;
    let _ = std::fs::remove_dir_all(&prev);
    report.notes.push(format!("Pioneer {} is on this machine.", new_list.release));
    Ok(report)
}

/// `--seaweedfs-identity <file>`: SeaweedFS's service file runs this at each start. One identity per consumer
/// whose keys are in the secrets, each scoped to the bucket in `~/.pioneer/config`. Each key comes from the
/// environment when a deployment gives it there, else from ~/.pioneer/secrets (SeaweedFS's service file does not
/// load the secrets into its environment).
pub fn write_seaweedfs_identity(home: &Home, path: &Path) -> anyhow::Result<()> {
    let config = Config::load(home)?;
    if config.datalake.bucket.is_empty() {
        bail!("datalake.bucket is not set in ~/.pioneer/config");
    }
    let file = Secrets::load(home)?;
    let env = |n: &str| {
        std::env::var(n).ok().filter(|v| !v.is_empty()).or_else(|| file.get(n).filter(|v| !v.is_empty()).map(str::to_string))
    };
    let mut keys = Vec::new();
    for (name, access, secret) in secrets::STORAGE_IDENTITIES {
        match (env(access), env(secret)) {
            (Some(a), Some(s)) => keys.push((name, a, s)),
            _ => eprintln!("{access} / {secret} are not set in ~/.pioneer/secrets: no identity for {name}"),
        }
    }
    if keys.is_empty() {
        bail!("no storage keys are set in ~/.pioneer/secrets (S3_DATALAKE_ACCESS_KEY …)");
    }
    let mut text = system::seaweedfs_identity(&config.datalake.bucket, &config.datalake.assets_bucket(), &keys);
    // While Install makes the person's bucket, and only then: its one-time setup identity (see make_bucket).
    if let Ok(setup) = std::fs::read_to_string(setup_key_file(home, &config)) {
        let mut lines = setup.lines();
        let (key, bucket) = (lines.next().unwrap_or(""), lines.next().unwrap_or(&config.datalake.bucket));
        if let Some((a, s)) = key.split_once(':') {
            let mut doc: serde_json::Value = serde_json::from_str(&text)?;
            doc["identities"].as_array_mut().expect("identities").push(serde_json::json!({
                "name": "pioneer-setup",
                "credentials": [{ "accessKey": a, "secretKey": s }],
                "actions": ["Admin"],
                "account": system::seaweedfs_account(bucket)
            }));
            text = doc.to_string();
        }
    }
    // While a backup is loaded beside the memory in use, and only then: a one-time key for the new buckets alone.
    if let Ok(restore) = std::fs::read_to_string(restore_key_file(home, &config)) {
        let lines: Vec<&str> = restore.lines().collect();
        if let ([_, bucket, assets], Some((a, s))) = (&lines[..], lines.first().and_then(|k| k.split_once(':'))) {
            let one: serde_json::Value =
                serde_json::from_str(&system::seaweedfs_identity(bucket, assets, &[("restore", a.to_string(), s.to_string())]))?;
            let mut doc: serde_json::Value = serde_json::from_str(&text)?;
            doc["identities"].as_array_mut().expect("identities").push(one["identities"][0].clone());
            text = doc.to_string();
        }
    }
    crate::config::write_private(path, text.as_bytes())
}

/// The one-time setup key's file, in SeaweedFS's own data folder (owner-only), present only while Install
/// makes the bucket.
fn setup_key_file(home: &Home, c: &Config) -> std::path::PathBuf {
    c.data_dir(home, "seaweedfs").join("setup.key")
}

/// The one-time restore key's file, beside it: the key, the new bucket and its files' bucket, a line each. Present
/// only while `pioneer restore` loads a backup.
pub(crate) fn restore_key_file(home: &Home, c: &Config) -> std::path::PathBuf {
    c.data_dir(home, "seaweedfs").join("restore.key")
}

/// Waits until SeaweedFS's catalog lists the tables of the config's bucket for this key.
pub(crate) fn wait_catalog(c: &Config, key: &str, wait: Duration) -> anyhow::Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into();
    let ns = if c.datalake.namespace.is_empty() { crate::config::NAMESPACE } else { &c.datalake.namespace };
    let url = format!("http://127.0.0.1:{}/v1/namespace/{}${ns}/table/list", c.seaweedfs.catalog_port, c.datalake.bucket);
    let until = Instant::now() + wait;
    loop {
        let status = agent.get(&url).header("x-api-key", key).call().map(|r| r.status().as_u16()).unwrap_or(0);
        if status == 200 {
            return Ok(());
        }
        if Instant::now() > until {
            bail!("SeaweedFS does not answer for {} ({status})", c.datalake.bucket);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The result line for making the memory's storage (its two buckets), on Install and on Update.
fn buckets_step(home: &Home, c: &Config) -> Step {
    match make_bucket(home, c) {
        Ok(()) => Step::ok("Made your memory's storage", ""),
        Err(e) => Step::bad("Making your memory's storage", format!("{e:#}")),
    }
}

/// Makes the person's bucket and the store's namespace in it, through SeaweedFS's Lance catalog, and the plain
/// S3 bucket for the store's files beside it, with a signed CreateBucket. A bucket can only be made by an
/// identity allowed every bucket, and the three Pioneer keeps are each allowed only their own: so SeaweedFS
/// starts once with a setup identity whose keys exist for this step only, the buckets and namespace are made
/// with it ("already there" is done, so Update runs it too), the key is deleted and SeaweedFS starts again
/// without it. The setup identity's account owns both buckets. Stops SeaweedFS's units on the way out; the
/// caller starts the part. The buckets are the given config's, which `pioneer restore` has not saved yet: the key's
/// file names the account they belong to.
pub(crate) fn make_bucket(home: &Home, c: &Config) -> anyhow::Result<()> {
    // A restore that was killed left its key: it goes before SeaweedFS starts again.
    let _ = std::fs::remove_file(restore_key_file(home, c));
    let file = setup_key_file(home, c);
    let key = format!("{}:{}", random_token(20)?, random_token(20)?);
    crate::config::write_private(&file, format!("{key}\n{}\n", c.datalake.bucket).as_bytes())?;
    let result = (|| -> anyhow::Result<()> {
        system::systemctl(&["restart", "pioneer-seaweedfs.service"])?;
        let catalog = c.seaweedfs.catalog_port;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into();
        let bucket = &c.datalake.bucket;
        let ns = if c.datalake.namespace.is_empty() { crate::config::NAMESPACE } else { &c.datalake.namespace };
        for id in [bucket.clone(), format!("{bucket}${ns}")] {
            let url = format!("http://127.0.0.1:{catalog}/v1/namespace/{}/create", id);
            // SeaweedFS answers once its catalog and filer are up: ask for a while.
            let until = Instant::now() + Duration::from_secs(60);
            loop {
                let (status, body) = match agent.post(&url).header("x-api-key", &key).send_empty() {
                    Ok(mut r) => (r.status().as_u16(), r.body_mut().read_to_string().unwrap_or_default()),
                    Err(e) => (0, e.to_string()),
                };
                if (200..300).contains(&status) || status == 409 || body.contains("already exists") {
                    break;
                }
                if Instant::now() > until {
                    bail!("SeaweedFS did not make {id}: {status} {}", body.trim());
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        let (access, secret) = key.split_once(':').expect("made with a ':'");
        // The Datalake Service may have made its files' bucket itself (an install updated by an old menu): its own
        // key reaching the bucket says it is the person's.
        let secrets = Secrets::load(home)?;
        let user = secrets.get("S3_DATALAKE_ACCESS_KEY").zip(secrets.get("S3_DATALAKE_SECRET_KEY"));
        crate::s3::create_bucket(c.seaweedfs.s3_port, &c.datalake.assets_bucket(), (access, secret), user)
    })();
    let _ = std::fs::remove_file(&file);
    let _ = system::systemctl(&["stop", "pioneer-seaweedfs.service"]);
    result
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_gateways_cache_goes_and_nothing_else_does() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let make = |root: &std::path::Path| {
            for f in ["s/1-aabbccdd", "p/0a1b/d", "empty-home", "shims"] {
                std::fs::create_dir_all(root.join(f)).unwrap();
            }
            std::fs::write(root.join("empty-sccache.conf"), "").unwrap();
        };
        make(&cache);
        remove_gateway_cache(&cache);
        assert!(!cache.exists(), "empty afterwards, so it goes too");

        make(&cache);
        std::fs::write(cache.join("mine"), "x").unwrap();
        remove_gateway_cache(&cache);
        let left: Vec<_> = std::fs::read_dir(&cache).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["mine"]);

        let elsewhere = dir.path().join("elsewhere");
        make(&elsewhere);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        remove_gateway_cache(&link);
        assert!(elsewhere.join("s").exists(), "a linked folder is not followed");
    }

    #[test]
    fn a_service_file_without_the_storage_settings_is_old() {
        let dir = tempfile::tempdir().unwrap();
        let home = super::Home::at(dir.path());
        let file = home.units().join("pioneer-seaweedfs.service");
        assert!(!super::storage_file_is_old(&home), "no memory here: nothing to repair");
        std::fs::create_dir_all(home.units()).unwrap();
        let (volumes, quiet) = (crate::system::SEAWEEDFS_VOLUMES, crate::system::SEAWEEDFS_NO_REPORTS);
        for (flags, old) in [(String::new(), true), (volumes.into(), true), (format!("{volumes} {quiet}"), false)] {
            std::fs::write(&file, format!("[Service]\nExecStart=weed server -dir=x {flags} -s3\n")).unwrap();
            assert_eq!(super::storage_file_is_old(&home), old, "{flags}");
        }
    }

    #[test]
    fn seaweedfs_identity_file_reads_its_keys_from_the_secrets_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let mut c = Config::default();
        c.datalake.bucket = "pioneer-person".into();
        c.save(&home).unwrap();
        let mut s = Secrets::default();
        for (name, access, secret) in secrets::STORAGE_IDENTITIES {
            s.set(access, &format!("a-{name}")).unwrap();
            s.set(secret, &format!("s-{name}")).unwrap();
        }
        s.save(&home).unwrap();
        let out = dir.path().join("s3.json");
        write_seaweedfs_identity(&home, &out).unwrap();
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let ids = j["identities"].as_array().unwrap();
        assert_eq!(ids.len(), 3);
        for (i, (name, _, _)) in secrets::STORAGE_IDENTITIES.iter().enumerate() {
            assert_eq!(ids[i]["name"], format!("pioneer-{name}"));
            assert_eq!(ids[i]["credentials"][0]["accessKey"], format!("a-{name}"));
            assert_eq!(ids[i]["credentials"][0]["secretKey"], format!("s-{name}"));
        }
    }

    #[test]
    fn a_restore_key_reaches_only_the_new_storage() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let mut c = Config::default();
        c.datalake.bucket = "pioneer-person".into();
        c.save(&home).unwrap();
        let mut s = Secrets::default();
        s.set("S3_DATALAKE_ACCESS_KEY", "a").unwrap();
        s.set("S3_DATALAKE_SECRET_KEY", "s").unwrap();
        s.save(&home).unwrap();
        crate::config::write_private(&restore_key_file(&home, &c), b"ra:rs\nnew\nnew-assets\n").unwrap();
        crate::config::write_private(&setup_key_file(&home, &c), b"xa:xs\nnew\n").unwrap();
        let out = dir.path().join("s3.json");
        write_seaweedfs_identity(&home, &out).unwrap();
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let by = |name: &str| j["identities"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap().clone();
        let (own, setup, restore) = (by("pioneer-datalake"), by("pioneer-setup"), by("pioneer-restore"));
        assert_eq!(own["account"]["id"], "pioneer-person");
        assert_eq!((&setup["account"]["id"], &restore["account"]["id"]), (&"new".into(), &"new".into()));
        assert_eq!(restore["credentials"][0]["secretKey"], "rs");
        for a in restore["actions"].as_array().unwrap() {
            assert!(a.as_str().unwrap().ends_with(":new") || a.as_str().unwrap().ends_with(":new-assets"), "{a}");
        }
        assert!(!own["actions"].to_string().contains("new"));
    }

    #[test]
    fn the_editor_opens_at_its_plain_address() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let mut c = Config::default();
        c.save(&home).unwrap();
        assert_eq!(editor_address(&home), None);
        assert!(open_editor(&home, Duration::ZERO)[0].contains("isn't installed"));
        c.gateway.here = true;
        c.save(&home).unwrap();
        assert_eq!(editor_address(&home), Some(format!("http://127.0.0.1:{}", Part::Gateway.port(&c))));
    }

    #[test]
    fn an_editor_that_is_not_running_is_said_so() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = Config::default();
        c.gateway.here = true;
        c.gateway.port = listener.local_addr().unwrap().port();
        c.save(&home).unwrap();
        let address = editor_address(&home).unwrap();
        assert!(answers(&address));
        drop(listener);
        // A program another test starts at this moment holds the listener too, until it is running.
        let until = Instant::now() + Duration::from_secs(5);
        while answers(&address) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!answers(&address));
        assert_eq!(open_editor(&home, Duration::ZERO)[0], format!("The Editor isn't answering at {address}."));
    }
    use super::*;

    #[test]
    fn removing_the_gateway_takes_only_the_adapters_npx_kept() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let npx = dir.path().join(".npm/_npx");
        let put = |name: &str, json: &str| {
            std::fs::create_dir_all(npx.join(name)).unwrap();
            std::fs::write(npx.join(name).join("package.json"), json).unwrap();
        };
        put("a", r#"{"dependencies":{"@agentclientprotocol/codex-acp":"^2.14.1"}}"#);
        put("b", r#"{"dependencies":{"@agentclientprotocol/claude-agent-acp":"^0.117.1"}}"#);
        put("mixed", r#"{"dependencies":{"@agentclientprotocol/codex-acp":"^2","left-pad":"^1"}}"#);
        put("theirs", r#"{"dependencies":{"@tailwindcss/cli":"^4.3.3"}}"#);
        put("empty", r#"{"dependencies":{}}"#);
        put("broken", "not json");
        std::fs::create_dir_all(npx.join("no-package")).unwrap();

        assert_eq!(remove_adapter_downloads(&home), 2);
        let mut left: Vec<_> = std::fs::read_dir(&npx).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["broken", "empty", "mixed", "no-package", "theirs"]);
        assert_eq!(remove_adapter_downloads(&Home::at(dir.path().join("nobody"))), 0);
    }
}
