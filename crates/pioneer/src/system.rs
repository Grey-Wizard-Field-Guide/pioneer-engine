//! The person's own background services: systemd user units in `~/.config/systemd/user/`, written by the
//! install with no path outside `~/.pioneer`; starting, stopping, their state, their last log lines, and
//! whether they keep running after logout (the system keeps that answer; we keep no copy).

use crate::config::Config;
use crate::parts::Part;
use crate::paths::Home;
use crate::versions::VersionList;
use anyhow::{Context, bail};
use std::process::Command;

/// `%h/...` for a path under the home folder, so a service file names no one's home.
fn h(home: &Home, p: &std::path::Path) -> String {
    match p.strip_prefix(&home.home) {
        Ok(rest) => format!("%h/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// One argument on an `ExecStart=` line.
fn quote(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:%,@+".contains(c)) {
        arg.to_string()
    } else {
        format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Desktop-safe limits: background storage work never starves the
/// person's desktop. Only what a user unit can enforce: the user manager delegates the cpu, memory and pids
/// controllers and not io, so the disk throttle is the I/O scheduling class and priority (per process), never
/// IOWeight. No machine-specific device path.
pub const SEAWEEDFS_LIMITS: &str = "Nice=10\nCPUQuota=400%\nCPUWeight=35\nIOSchedulingClass=best-effort\nIOSchedulingPriority=7\n\
                                    MemoryHigh=2G\nMemoryMax=4G\nMemorySwapMax=0\n";
/// The local models: below the desktop for the processor; room for the models in memory when they run on the
/// processor alone (measured: about 6 GB for both models with their context, on the processor).
pub const MODELS_LIMITS: &str = "Nice=10\nCPUWeight=35\nIOSchedulingClass=best-effort\nIOSchedulingPriority=7\n\
                                 MemoryHigh=7G\nMemoryMax=10G\nMemorySwapMax=0\n";
/// The worker's upkeep runs only when the disk is otherwise idle.
pub const WORKER_LIMITS: &str = "Nice=19\nCPUQuota=200%\nCPUWeight=20\nIOSchedulingClass=idle\n\
                                 MemoryHigh=2G\nMemoryMax=4G\nMemorySwapMax=0\n";
/// SeaweedFS keeps each bucket in volumes of its own, seven at once for a new bucket, and by default allows eight in
/// all: the memory's tables take them, and its files or a restored memory beside it then have nowhere to go. So many
/// small volumes instead; a volume takes only the space of what is in it.
pub const SEAWEEDFS_VOLUMES: &str = "-master.volumeSizeLimitMB=1024 -volume.max=800";
/// SeaweedFS sends anonymous usage statistics to its makers unless told not to.
pub const SEAWEEDFS_NO_REPORTS: &str = "-master.telemetry=false";
/// The Datalake Service's, in its drop-in (a shipped service file is left as it is).
pub const DATALAKE_LIMITS: &str = "Nice=10\nCPUWeight=40\nIOSchedulingClass=best-effort\nIOSchedulingPriority=6\n\
                                   MemoryHigh=2G\nMemoryMax=4G\n";

/// The text of one service file.
pub fn unit_text(home: &Home, c: &Config, list: &VersionList, unit: &str) -> anyhow::Result<String> {
    let bin = |piece: &str| {
        let folder = list.parts.get(piece).map(|p| p.folder_name(piece)).unwrap_or(piece);
        h(home, &home.part_bin(folder))
    };
    let program = |piece: &str| -> anyhow::Result<String> {
        let p = list.parts.get(piece).with_context(|| format!("the version list has no {piece}"))?;
        let mut line = format!("{}/{}", bin(piece), p.program);
        for a in &p.args {
            line.push(' ');
            line.push_str(&quote(a));
        }
        Ok(line)
    };
    let sw_data = h(home, &c.data_dir(home, "seaweedfs"));
    let s = &c.seaweedfs;
    // The services that read keys from their environment load the secrets file; SeaweedFS and its admin need none
    // (SeaweedFS's identity file is written by its pre-start step, which reads the secrets file itself).
    let plain = "UMask=0077\nRestart=on-failure\nRestartSec=5\n";
    let common = format!("EnvironmentFile=-%h/.pioneer/secrets\n{plain}");
    let install = "\n[Install]\nWantedBy=default.target\n";
    let text = match unit {
        "pioneer-gateway.service" | "pioneer-datalake.service" | "pioneer-memory-builder.service" => {
            let part = match unit {
                "pioneer-gateway.service" => Part::Gateway,
                "pioneer-datalake.service" => Part::Datalake,
                _ => Part::MemoryBuilder,
            };
            let piece = part.key();
            // A release that ships its own service file: copied as it is (its own lines name its folder).
            if let Some(shipped) = list.parts.get(piece).filter(|p| !p.unit.is_empty()) {
                let path = home.part_bin(shipped.folder_name(piece)).join(&shipped.unit);
                return std::fs::read_to_string(&path)
                    .with_context(|| format!("{} ships no service file at {}", part.name(), path.display()));
            }
            let note = "";
            let after = if part == Part::Datalake {
                "Wants=pioneer-seaweedfs.service\nAfter=network-online.target pioneer-seaweedfs.service\n"
            } else {
                "After=network-online.target\n"
            };
            format!(
                "# Written by the Pioneer menu. Its settings are in ~/.pioneer/config; change them from `pioneer`.{note}\n\
                 [Unit]\nDescription=Pioneer: {}\n{after}\n\
                 [Service]\nType=exec\nEnvironment=PIONEER_HOME=%h/.pioneer\n{common}\
                 WorkingDirectory={}\nExecStart={}\n{install}",
                part.service_name(),
                h(home, &c.data_dir(home, part.data_folder())),
                program(piece)?,
            )
        }
        "pioneer-seaweedfs.service" => format!(
            "# Written by the Pioneer menu. SeaweedFS (Chris Lu and contributors, Apache-2.0), part of the Datalake Service.\n\
             # Always on this machine only. Its identity file is written from ~/.pioneer/secrets at each start: one identity per\n\
             # consumer (the Datalake Service, the worker, the Memory Builder Service), each scoped to the person's bucket;\n\
             # the Datalake Service's also to the files' bucket beside it.\n\
             [Unit]\nDescription=Pioneer: SeaweedFS, for the Datalake Service\n\n\
             [Service]\nType=exec\n{plain}{SEAWEEDFS_LIMITS}\
             ExecStartPre=%h/.pioneer/bin/pioneer --seaweedfs-identity {sw_data}/s3.json\n\
             ExecStart={}/weed server -ip=127.0.0.1 -ip.bind=127.0.0.1 -dir={sw_data} {SEAWEEDFS_VOLUMES} {SEAWEEDFS_NO_REPORTS} -s3 -s3.port={} -s3.port.lance={} -s3.config={sw_data}/s3.json\n{install}",
            bin("seaweedfs"),
            s.s3_port,
            s.catalog_port,
        ),
        "pioneer-seaweedfs-admin.service" => format!(
            "# Written by the Pioneer menu. SeaweedFS's admin: it hands the worker its upkeep jobs. Always on this machine only.\n\
             [Unit]\nDescription=Pioneer: SeaweedFS's admin, for the Datalake Service\n\
             Wants=pioneer-seaweedfs.service\nAfter=pioneer-seaweedfs.service\n\n\
             [Service]\nType=exec\n{plain}\
             ExecStart={}/weed admin -ip=127.0.0.1 -port={} -port.grpc={} -master=127.0.0.1:9333 -dataDir={sw_data}/admin -lance.port={} -port.legacy=0\n{install}",
            bin("seaweedfs"),
            s.admin_port,
            s.admin_port as u32 + 10000,
            s.catalog_port,
        ),
        "pioneer-seaweedfs-worker.service" => format!(
            "# Written by the Pioneer menu. SeaweedFS's maintenance worker (upstream build); it dials the admin's gRPC port, +10000. Its keys come from\n\
             # ~/.pioneer/secrets (its own identity, S3_WORKER_*); the shell copies them across by name, so no key is on its command line.\n\
             # Three crashes in 15 minutes and it stays stopped (the menu says so) rather than loop against the desktop.\n\
             [Unit]\nDescription=Pioneer: SeaweedFS's worker, for the Datalake Service\n\
             Wants=pioneer-seaweedfs-admin.service\nAfter=pioneer-seaweedfs-admin.service\nStartLimitBurst=3\nStartLimitIntervalSec=900\n\n\
             [Service]\nType=exec\nEnvironmentFile=-%h/.pioneer/secrets\nUMask=0077\nRestart=on-failure\nRestartSec=60\n{WORKER_LIMITS}\
             Environment=WEED_ADMIN=127.0.0.1:{}\nEnvironment=WEED_LANCE_NAMESPACE=http://127.0.0.1:{}\nEnvironment=WEED_WORKER_ID=pioneer-worker\n\
             ExecStart=/bin/sh -c 'WEED_S3_ACCESS_KEY=\"$${{S3_WORKER_ACCESS_KEY}}\" WEED_S3_SECRET_KEY=\"$${{S3_WORKER_SECRET_KEY}}\" exec {}/weed-worker'\n{install}",
            s.admin_port,
            s.catalog_port,
            bin("seaweedfs_worker"),
        ),
        "pioneer-models.service" => {
            let data = h(home, &c.data_dir(home, "models"));
            format!(
                "# Written by the Pioneer menu. Pioneer Model Manager runs llama.cpp's llama-server (the ggml authors, MIT), on this\n\
                 # machine only. Its key comes from ~/.pioneer/secrets (MODEL_KEY_LOCAL) through a file written at each start, owner-only,\n\
                 # never on a command line or in its environment. Exit 3: the models need a graphics card this machine cannot use; it is not restarted.\n\
                 [Unit]\nDescription=Pioneer: local models (Pioneer Model Manager)\nStartLimitBurst=3\nStartLimitIntervalSec=900\n\n\
                 [Service]\nType=exec\nUMask=0077\nRestart=on-failure\nRestartSec=10\n\
                 RestartPreventExitStatus=3\n{MODELS_LIMITS}\
                 ExecStartPre=%h/.pioneer/bin/pioneer --models-key-file {data}/api-key\n\
                 ExecStart={}/pioneer-modelmanager serve --data {data} --port {}{} --api-key-file {data}/api-key\n{install}",
                bin("modelmanager"),
                c.models.port,
                if c.models.cpu { " --profile cpu" } else { "" },
            )
        }
        other => bail!("no service file called {other}"),
    };
    Ok(text)
}

/// SeaweedFS's identity file (written at each start, owner-only): one identity per consumer, each allowed only
/// the person's bucket; the Datalake Service's, and only its, also the files' bucket (least privilege: the
/// worker and the Memory Builder Service can never touch the files). `keys` is `(name, access, secret)`.
pub fn seaweedfs_identity(bucket: &str, assets_bucket: &str, keys: &[(&str, String, String)]) -> String {
    let identities: Vec<serde_json::Value> = keys
        .iter()
        .map(|(name, access, secret)| {
            let mut buckets = vec![bucket];
            // A restore loads the files too, under a key of its own.
            if ["datalake", "restore"].contains(name) {
                buckets.push(assets_bucket);
            }
            let actions: Vec<String> = buckets
                .iter()
                .flat_map(|b| ["Admin", "Read", "Write", "List", "Tagging"].map(|a| format!("{a}:{b}")))
                .collect();
            serde_json::json!({
                "name": format!("pioneer-{name}"),
                "credentials": [{ "accessKey": access, "secretKey": secret }],
                "actions": actions,
                "account": seaweedfs_account(bucket)
            })
        })
        .collect();
    serde_json::json!({ "identities": identities }).to_string()
}

/// The person's account in SeaweedFS, which every Pioneer identity belongs to. SeaweedFS's catalog lets only
/// the account that owns a table bucket make tables in it: the bucket is made by the one-time setup identity
/// and its tables by the Datalake Service's own, so both are this one account.
pub fn seaweedfs_account(bucket: &str) -> serde_json::Value {
    serde_json::json!({ "id": bucket, "displayName": format!("Pioneer, {bucket}") })
}

/// The drop-in that orders a shipped Datalake Service file after our SeaweedFS (its own file is left as it is).
pub const DATALAKE_DROPIN: &str = "pioneer-datalake.service.d/pioneer-seaweedfs.conf";
/// The Datalake Service's limits, as a drop-in whether its service file is ours or shipped.
pub const DATALAKE_LIMITS_DROPIN: &str = "pioneer-datalake.service.d/pioneer-limits.conf";
/// The Datalake Service waits for SeaweedFS to answer before it starts, whether its service file is ours or shipped.
pub const DATALAKE_READY_DROPIN: &str = "pioneer-datalake.service.d/pioneer-storage-ready.conf";

/// After a reboot SeaweedFS can take a while to answer; started too early the Datalake Service runs on without its
/// storage. So its start first waits for SeaweedFS's S3 port (up to 120 s; then the start fails and is tried again
/// in 5 s). The start's own time limit covers that wait.
fn datalake_ready_dropin(home: &Home, c: &Config) -> String {
    // The service refuses a backup folder inside SeaweedFS's own data; only the menu knows where that is.
    let data = quote(&format!("PIONEER_SEAWEEDFS_DATA_DIR={}", h(home, &c.data_dir(home, "seaweedfs"))));
    format!(
        "# Written by the Pioneer menu: the Datalake Service starts once SeaweedFS answers, and knows where its data is.\n\
         [Service]\nTimeoutStartSec=150\nExecStartPre=%h/.pioneer/bin/pioneer --wait-for-storage {}\nEnvironment={data}\n",
        c.seaweedfs.s3_port
    )
}

fn datalake_limits_dropin() -> String {
    format!("# Written by the Pioneer menu: desktop-safe limits for the Datalake Service.\n[Service]\n{DATALAKE_LIMITS}")
}

fn datalake_dropin() -> String {
    "# Written by the Pioneer menu: the Datalake Service starts after SeaweedFS, which it keeps everything in.\n\
     [Unit]\nWants=pioneer-seaweedfs.service pioneer-seaweedfs-admin.service pioneer-seaweedfs-worker.service\n\
     After=pioneer-seaweedfs.service\n"
        .to_string()
}

pub fn write_units(home: &Home, c: &Config, list: &VersionList, part: Part) -> anyhow::Result<()> {
    std::fs::create_dir_all(home.units())?;
    for u in part.units() {
        std::fs::write(home.units().join(u), unit_text(home, c, list, u)?)?;
    }
    if part == Part::Datalake {
        let limits = home.units().join(DATALAKE_LIMITS_DROPIN);
        std::fs::create_dir_all(limits.parent().expect("a folder"))?;
        std::fs::write(limits, datalake_limits_dropin())?;
        std::fs::write(home.units().join(DATALAKE_READY_DROPIN), datalake_ready_dropin(home, c))?;
        let order = home.units().join(DATALAKE_DROPIN);
        if list.parts.get("datalake").is_some_and(|p| !p.unit.is_empty()) {
            std::fs::write(order, datalake_dropin())?;
        } else {
            let _ = std::fs::remove_file(order);
        }
    }
    Ok(())
}

pub fn remove_units(home: &Home, part: Part) {
    for u in part.units() {
        let _ = std::fs::remove_file(home.units().join(u));
    }
    if part == Part::Datalake {
        let path = home.units().join(DATALAKE_DROPIN);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(home.units().join(DATALAKE_LIMITS_DROPIN));
        let _ = std::fs::remove_file(home.units().join(DATALAKE_READY_DROPIN));
        let _ = std::fs::remove_dir(path.parent().expect("a folder"));
    }
}

/// `systemctl --user …`; the error carries systemctl's own words. In a process group of its own: Ctrl+C in the
/// terminal must not cut a stop or a start short.
pub fn systemctl(args: &[&str]) -> anyhow::Result<String> {
    // The service manager belongs to whoever runs the tests: a test that stops or starts a unit would do it to theirs.
    if cfg!(test) {
        bail!("systemctl --user {}: not run by the tests", args.join(" "));
    }
    let out = std::os::unix::process::CommandExt::process_group(&mut Command::new("systemctl"), 0)
        .arg("--user")
        .args(args)
        .output()
        .context("systemctl is needed")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("systemctl --user {}: {}", args.join(" "), err);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The project services a Gateway Service on `port` started: transient units
/// `pioneer-svc-<port>-<project>-<name>.service`, and unit files of the same name it enabled for the ones that
/// start on their own. Loaded units and unit files both count; each name once.
pub fn project_service_units(port: u16) -> Vec<String> {
    let pattern = format!("pioneer-svc-{port}-*");
    let mut names = Vec::new();
    for args in [
        ["list-units", "--all", "--plain", "--no-legend", pattern.as_str()],
        ["list-unit-files", "--plain", "--no-legend", "--no-pager", pattern.as_str()],
    ] {
        if let Ok(out) = systemctl(&args) {
            names.extend(unit_names(&out));
        }
    }
    names.sort();
    names.dedup();
    names
}

/// The first column of `systemctl list-units/list-unit-files --plain --no-legend`, project services only.
fn unit_names(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|n| n.starts_with("pioneer-svc-") && n.ends_with(".service"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod project_service_tests {
    #[test]
    fn tests_never_reach_the_service_manager() {
        let e = super::systemctl(&["show-environment"]).unwrap_err().to_string();
        assert!(e.contains("not run by the tests"), "{e}");
        let e = super::set_lingering(!super::lingering()).unwrap_err().to_string();
        assert!(e.contains("not run by the tests"), "{e}");
    }

    #[test]
    fn reads_unit_names_from_both_listings() {
        let units = "pioneer-svc-8700-ab12cd34ef56-docs.service loaded active running docs\n\
                     pioneer-gateway.service loaded active running Gateway\n";
        let files = "pioneer-svc-8700-ab12cd34ef56-site.service linked enabled\n";
        assert_eq!(super::unit_names(units), vec!["pioneer-svc-8700-ab12cd34ef56-docs.service"]);
        assert_eq!(super::unit_names(files), vec!["pioneer-svc-8700-ab12cd34ef56-site.service"]);
        assert!(super::unit_names("").is_empty());
    }
}

/// The person's service manager answers.
pub fn user_manager_ok() -> anyhow::Result<()> {
    systemctl(&["show-environment"]).map(|_| ())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitState {
    pub active: String,
    pub sub: String,
    pub since: String,
    pub enabled: String,
    /// systemd's Result. Some versions say "start-limit-hit" when it gave up restarting it; others (systemd 255,
    /// Ubuntu 24.04) keep the last crash's ("signal", "exit-code").
    pub result: String,
    /// How often systemd restarted it, and how many starts its limit allows (0: no limit).
    pub restarts: u32,
    pub start_limit: u32,
}

impl UnitState {
    pub fn running(&self) -> bool {
        self.active == "active"
    }
    /// systemd stopped restarting it: its start limit was hit, said either way.
    pub fn gave_up(&self) -> bool {
        self.active == "failed"
            && (self.result == "start-limit-hit" || (self.start_limit > 0 && self.restarts >= self.start_limit))
    }
    pub fn word(&self) -> &'static str {
        match self.active.as_str() {
            "active" => "running",
            "activating" | "reloading" => "starting",
            "deactivating" => "stopping",
            "failed" if self.gave_up() => "stopped after repeated crashes",
            "failed" => "failed",
            "" => "not installed",
            _ => "stopped",
        }
    }
}

pub fn unit_state(unit: &str) -> UnitState {
    let Ok(out) = systemctl(&[
        "show",
        unit,
        "-p",
        "ActiveState,SubState,ActiveEnterTimestamp,UnitFileState,LoadState,Result,NRestarts,StartLimitBurst",
    ]) else {
        return UnitState::default();
    };
    let mut s = UnitState::default();
    let mut loaded = true;
    for line in out.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k {
                "ActiveState" => s.active = v.to_string(),
                "SubState" => s.sub = v.to_string(),
                "UnitFileState" => s.enabled = v.to_string(),
                "Result" => s.result = v.to_string(),
                "NRestarts" => s.restarts = v.parse().unwrap_or(0),
                "StartLimitBurst" => s.start_limit = v.parse().unwrap_or(0),
                "LoadState" => loaded = v != "not-found",
                "ActiveEnterTimestamp" => {
                    // "Sat 2026-11-07 09:12:04 UTC" → "09:12"
                    s.since = v
                        .split_whitespace()
                        .nth(2)
                        .map(|t| t.chars().take(5).collect())
                        .unwrap_or_default();
                }
                _ => {}
            }
        }
    }
    if !loaded {
        return UnitState::default();
    }
    s
}

/// Its last few log lines, as `(HH:MM:SS, message)`: the person's own journal first, then the system
/// journal's copy of their unit's lines.
pub fn last_log_lines(unit: &str, n: usize) -> Vec<(String, String)> {
    let n = n.to_string();
    let field = format!("_SYSTEMD_USER_UNIT={unit}");
    let attempts: [Vec<&str>; 2] = [
        vec!["--user", "-u", unit, "-n", &n, "--no-pager", "-o", "short-iso", "-q"],
        vec![&field, "-n", &n, "--no-pager", "-o", "short-iso", "-q"],
    ];
    for args in attempts {
        let Ok(out) = Command::new("journalctl").args(&args).output() else { continue };
        let lines: Vec<(String, String)> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.starts_with("--") && !l.trim().is_empty())
            .map(|l| {
                // 2026-11-07T09:12:04+00:00 host program[pid]: message
                let mut parts = l.splitn(4, ' ');
                let stamp = parts.next().unwrap_or("");
                let _host = parts.next();
                let _program = parts.next();
                let msg = parts.next().unwrap_or("").to_string();
                let time = stamp.split('T').nth(1).map(|t| t.chars().take(8).collect()).unwrap_or_default();
                (time, msg)
            })
            .collect();
        if !lines.is_empty() {
            return lines;
        }
    }
    Vec::new()
}

/// Whether the person's services keep running after logout (systemd's "linger").
pub fn lingering() -> bool {
    let user = std::env::var("USER").unwrap_or_default();
    if !user.is_empty() && std::path::Path::new("/var/lib/systemd/linger").join(&user).exists() {
        return true;
    }
    Command::new("loginctl")
        .args(["show-user", &user, "-p", "Linger", "--value"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "yes")
        .unwrap_or(false)
}

/// Turns keeping running after logout on or off. logind decides who may: on a desktop the person may for
/// themselves; elsewhere it takes an administrator, so the menu asks through sudo (Linux asks for the
/// password on a terminal; without one, sudo is asked not to prompt).
pub fn set_lingering(on: bool) -> anyhow::Result<()> {
    if cfg!(test) {
        bail!("loginctl: not run by the tests");
    }
    // Named explicitly: with no login session (an ssh command, a container), loginctl cannot tell who asks.
    let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).or_else(|| {
        Command::new("id").arg("-un").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    });
    let user = user.context("cannot tell who you are")?;
    // Already as asked (an administrator turned it on, or an earlier install did): nothing to change, nothing to ask.
    if lingering() == on {
        return Ok(());
    }
    let verb = if on { "enable-linger" } else { "disable-linger" };
    let out = Command::new("loginctl").args([verb, &user]).output().context("loginctl is needed")?;
    if out.status.success() {
        return Ok(());
    }
    let first = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let has_sudo = Command::new("sh").args(["-c", "command -v sudo"]).output().is_ok_and(|o| o.status.success());
    if !has_sudo {
        bail!("{first}");
    }
    use std::io::IsTerminal;
    let mut sudo = Command::new("sudo");
    if !std::io::stdin().is_terminal() {
        sudo.arg("-n");
    }
    let status = sudo.args(["loginctl", verb, &user]).status().context("sudo")?;
    if status.success() && lingering() == on {
        Ok(())
    } else {
        bail!("{first}; an administrator can turn it on with: sudo loginctl {verb} {user}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> VersionList {
        VersionList::parse(
            r#"release = "0.1.0"
[parts.gateway]
version = "s"
program = "pioneer-standin"
args = ["--part", "gateway", "a b"]
stand_in = true
[parts.gateway.machines.x86_64]
url = "file:///x"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
"#,
        )
        .unwrap()
    }

    /// Every part, for the tests that write each service file.
    fn list_all() -> VersionList {
        let mut text = String::from("release = \"0.1.0\"\n");
        for piece in ["gateway", "datalake", "memory_builder"] {
            text.push_str(&format!(
                "[parts.{piece}]\nversion = \"s\"\nprogram = \"pioneer-standin\"\nstand_in = true\n\
                 [parts.{piece}.machines.x86_64]\nurl = \"file:///x\"\nsha256 = \"{}\"\n",
                "0".repeat(64)
            ));
        }
        VersionList::parse(&text).unwrap()
    }

    #[test]
    fn service_files_name_no_one_and_stay_in_pioneer() {
        let home = Home::at("/home/someone");
        let c = Config::default();
        let t = unit_text(&home, &c, &list(), "pioneer-gateway.service").unwrap();
        assert!(t.contains("ExecStart=%h/.pioneer/bin/gateway/pioneer-standin --part gateway \"a b\""));
        assert!(t.contains("EnvironmentFile=-%h/.pioneer/secrets"));
        assert!(!t.contains("/home/someone"));
        let sw = unit_text(&home, &c, &list(), "pioneer-seaweedfs.service").unwrap();
        assert!(sw.contains("-ip.bind=127.0.0.1"));
        assert!(sw.contains("-s3.port=8703 -s3.port.lance=8704"));
        assert!(sw.contains("-volume.max=800 -master.telemetry=false -s3 "), "room for the files' bucket and a restored memory beside the tables");
        assert!(sw.contains("%h/.pioneer/data/seaweedfs/s3.json"));
        let w = unit_text(&home, &c, &list(), "pioneer-seaweedfs-worker.service").unwrap();
        assert!(w.contains("WEED_ADMIN=127.0.0.1:8705\n"));
        // SeaweedFS is not PartOf the Datalake Service: a Datalake Service that restarts on failure must not take
        // the store's storage down with it; the menu stops and starts every unit of the part by name.
        assert!(!sw.contains("PartOf") && !w.contains("PartOf"));
        let a = unit_text(&home, &c, &list(), "pioneer-seaweedfs-admin.service").unwrap();
        assert!(a.contains("-port=8705 -port.grpc=18705") && a.contains("-port.legacy=0"));
        assert!(w.contains("\"$${S3_WORKER_ACCESS_KEY}\"") && w.contains("\"$${S3_WORKER_SECRET_KEY}\""));
        assert!(!w.contains("S3_ACCESS_KEY}"));
    }

    #[test]
    fn only_the_services_that_read_keys_from_their_environment_load_the_secrets() {
        let home = Home::at("/home/someone");
        let c = Config::default();
        for u in ["pioneer-seaweedfs.service", "pioneer-seaweedfs-admin.service", "pioneer-models.service"] {
            let t = unit_text(&home, &c, &list_all(), u).unwrap();
            assert!(!t.lines().any(|l| l.starts_with("EnvironmentFile")), "{u} loads the secrets");
            assert!(t.lines().any(|l| l == "UMask=0077"), "{u}");
        }
        for u in ["pioneer-gateway.service", "pioneer-datalake.service", "pioneer-memory-builder.service",
                  "pioneer-seaweedfs-worker.service"] {
            let t = unit_text(&home, &c, &list_all(), u).unwrap();
            assert!(t.lines().any(|l| l == "EnvironmentFile=-%h/.pioneer/secrets"), "{u}");
        }
    }

    #[test]
    fn the_local_models_run_on_this_machine_only_with_their_key_in_a_file() {
        let home = Home::at("/home/someone");
        let c = Config::default();
        let t = unit_text(&home, &c, &list_all(), "pioneer-models.service").unwrap();
        let service = t.split("[Service]").nth(1).unwrap().split("[Install]").next().unwrap().to_string();
        for line in ["Nice=10", "CPUWeight=35", "MemoryHigh=7G", "MemoryMax=10G", "MemorySwapMax=0", "Restart=on-failure",
                     "RestartPreventExitStatus=3", "UMask=0077"] {
            assert!(service.lines().any(|l| l == line), "pioneer-models lacks {line}");
        }
        let start = service.lines().find(|l| l.starts_with("ExecStart=")).unwrap();
        assert!(start.contains("pioneer-modelmanager serve") && start.contains("--port 8706"));
        assert!(start.contains("--api-key-file %h/.pioneer/data/models/api-key"), "{start}");
        assert!(!start.contains("--host") && !start.contains("listen-beyond") && !start.contains("MODEL_KEY"));
        assert!(service.lines().any(|l| l.starts_with("ExecStartPre=") && l.contains("--models-key-file")));
        assert!(!t.contains("IOWeight"));
        let mut cpu = c.clone();
        cpu.models.cpu = true;
        let t = unit_text(&home, &cpu, &list_all(), "pioneer-models.service").unwrap();
        assert!(t.lines().any(|l| l.starts_with("ExecStart=") && l.contains(" --profile cpu ")), "{t}");
    }

    #[test]
    fn units_carry_the_desktop_safe_limits_and_no_io_weight() {
        let home = Home::at("/home/someone");
        let c = Config::default();
        let sw = unit_text(&home, &c, &list_all(), "pioneer-seaweedfs.service").unwrap();
        let w = unit_text(&home, &c, &list_all(), "pioneer-seaweedfs-worker.service").unwrap();
        let service = |t: &str| t.split("[Service]").nth(1).unwrap().split("[Install]").next().unwrap().to_string();
        let unit = |t: &str| t.split("[Unit]").nth(1).unwrap().split("[Service]").next().unwrap().to_string();
        for line in ["Nice=10", "CPUQuota=400%", "CPUWeight=35", "IOSchedulingClass=best-effort", "IOSchedulingPriority=7",
                     "MemoryHigh=2G", "MemoryMax=4G", "MemorySwapMax=0", "Restart=on-failure", "RestartSec=5"] {
            assert!(service(&sw).lines().any(|l| l == line), "seaweedfs lacks {line}");
        }
        for line in ["Nice=19", "CPUQuota=200%", "CPUWeight=20", "IOSchedulingClass=idle", "MemoryHigh=2G", "MemoryMax=4G",
                     "MemorySwapMax=0", "Restart=on-failure", "RestartSec=60"] {
            assert!(service(&w).lines().any(|l| l == line), "worker lacks {line}");
        }
        for line in ["StartLimitBurst=3", "StartLimitIntervalSec=900"] {
            assert!(unit(&w).lines().any(|l| l == line), "worker's [Unit] lacks {line}");
        }
        assert!(!w.contains("StartLimitIntervalSec=0") && !w.contains("RestartSec=10"));
        // SeaweedFS itself serves every read and write: lowest best-effort, never idle.
        assert!(!sw.contains("IOSchedulingClass=idle"));
        for u in ["pioneer-gateway.service", "pioneer-datalake.service", "pioneer-seaweedfs.service",
                  "pioneer-seaweedfs-admin.service", "pioneer-seaweedfs-worker.service", "pioneer-memory-builder.service"] {
            let t = unit_text(&home, &c, &list_all(), u).unwrap();
            assert!(!t.contains("IOWeight") && !t.contains("/dev/"), "{u}");
            assert_eq!(t.matches("Restart=").count(), 1, "{u}");
        }
        assert!(!datalake_limits_dropin().contains("IOWeight"));
    }

    #[test]
    fn the_datalake_gets_its_limits_drop_in_with_our_own_service_file_too() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let c = Config::default();
        write_units(&home, &c, &list_all(), Part::Datalake).unwrap();
        let d = std::fs::read_to_string(home.units().join(DATALAKE_LIMITS_DROPIN)).unwrap();
        assert!(d.starts_with("# Written by the Pioneer menu"));
        let body: Vec<&str> = d.lines().skip(1).collect();
        assert_eq!(body, ["[Service]", "Nice=10", "CPUWeight=40", "IOSchedulingClass=best-effort", "IOSchedulingPriority=6",
                          "MemoryHigh=2G", "MemoryMax=4G"]);
        // Our own service file orders itself: no ordering drop-in.
        assert!(!home.units().join(DATALAKE_DROPIN).exists());
        remove_units(&home, Part::Datalake);
        assert!(!home.units().join("pioneer-datalake.service.d").exists());
    }

    #[test]
    fn a_worker_systemd_gave_up_on_reads_as_stopped_after_repeated_crashes() {
        let st = |active: &str, result: &str| UnitState { active: active.into(), result: result.into(), ..Default::default() };
        assert_eq!(st("failed", "start-limit-hit").word(), "stopped after repeated crashes");
        // systemd 255 (Ubuntu 24.04) keeps the last crash's result: three restarts against a limit of three.
        let ubuntu = UnitState { active: "failed".into(), result: "signal".into(), restarts: 3, start_limit: 3, ..Default::default() };
        assert_eq!(ubuntu.word(), "stopped after repeated crashes");
        let once = UnitState { restarts: 1, ..ubuntu.clone() };
        assert_eq!(once.word(), "failed");
        assert_eq!(st("failed", "exit-code").word(), "failed");
        assert_eq!(st("active", "success").word(), "running");
    }

    #[test]
    fn identity_file_has_one_identity_per_consumer_scoped_to_the_bucket() {
        // (The one-time setup identity is added by actions::write_seaweedfs_identity only while its key file exists.)
        let keys = [("datalake", "a1".to_string(), "s1".to_string()), ("worker", "a2".into(), "s2".into()),
                    ("memory-builder", "a3".into(), "s3".into())];
        let j: serde_json::Value =
            serde_json::from_str(&seaweedfs_identity("pioneer-person", "pioneer-person-assets", &keys)).unwrap();
        assert_eq!(j["identities"].as_array().unwrap().len(), 3);
        let actions = |i: usize| -> Vec<String> {
            j["identities"][i]["actions"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect()
        };
        // The Datalake Service's, and only its, reaches the files' bucket.
        let verbs = ["Admin", "Read", "Write", "List", "Tagging"];
        let want = |buckets: &[&str]| -> Vec<String> {
            buckets.iter().flat_map(|b| verbs.map(|v| format!("{v}:{b}"))).collect()
        };
        assert_eq!(actions(0), want(&["pioneer-person", "pioneer-person-assets"]));
        assert_eq!(actions(1), want(&["pioneer-person"]));
        assert_eq!(actions(2), want(&["pioneer-person"]));
        assert_eq!(j["identities"][2]["account"]["id"], "pioneer-person");
        assert_eq!(j["identities"][0]["name"], "pioneer-datalake");
        assert_eq!(j["identities"][1]["credentials"][0]["accessKey"], "a2");
        assert_eq!(j["identities"][1]["credentials"][0]["secretKey"], "s2");
        assert_eq!(j["identities"][0]["account"]["id"], "pioneer-person");
        assert_eq!(j["identities"][1]["account"]["id"], "pioneer-person");
    }

    #[test]
    fn a_shipped_service_file_is_copied_as_it_is_with_seaweedfs_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let shipped = "[Unit]\nDescription=theirs\n[Service]\nExecStart=%h/.pioneer/bin/datalake/bin/datalake\n";
        let folder = home.part_bin("datalake").join("systemd");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("pioneer-datalake.service"), shipped).unwrap();
        let list = VersionList::parse(
            r#"release = "0.1.0"
[parts.datalake]
version = "0.1.0"
folder = "datalake"
program = "bin/datalake"
unit = "systemd/pioneer-datalake.service"
[parts.datalake.machines.x86_64]
url = "file:///x.tar.zst"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
root = "datalake"
"#,
        )
        .unwrap();
        let c = Config::default();
        assert_eq!(unit_text(&home, &c, &list, "pioneer-datalake.service").unwrap(), shipped);
        write_units(&home, &c, &list, Part::Datalake).unwrap();
        assert_eq!(std::fs::read_to_string(home.units().join("pioneer-datalake.service")).unwrap(), shipped);
        let dropin = std::fs::read_to_string(home.units().join(DATALAKE_DROPIN)).unwrap();
        assert!(dropin.contains("Wants=pioneer-seaweedfs.service") && dropin.contains("After=pioneer-seaweedfs.service"));
        // The shipped file is untouched; its limits come in their own drop-in.
        let limits = std::fs::read_to_string(home.units().join(DATALAKE_LIMITS_DROPIN)).unwrap();
        assert!(limits.contains("[Service]\nNice=10\n") && limits.contains("MemoryMax=4G"));
        // Its start waits for SeaweedFS's S3 port, within a start time limit longer than the wait.
        let ready = std::fs::read_to_string(home.units().join(DATALAKE_READY_DROPIN)).unwrap();
        assert!(ready.contains(&format!("ExecStartPre=%h/.pioneer/bin/pioneer --wait-for-storage {}\n", c.seaweedfs.s3_port)));
        assert!(ready.contains("TimeoutStartSec=150\n"));
        assert!(ready.contains("\nEnvironment=PIONEER_SEAWEEDFS_DATA_DIR=%h/.pioneer/data/seaweedfs\n"));
        let moved = Config { data: "/big disk/pioneer".into(), ..Config::default() };
        assert!(datalake_ready_dropin(&home, &moved)
            .contains("\nEnvironment=\"PIONEER_SEAWEEDFS_DATA_DIR=/big disk/pioneer/seaweedfs\"\n"));
        remove_units(&home, Part::Datalake);
        assert!(!home.units().join("pioneer-datalake.service.d").exists());
    }
}
