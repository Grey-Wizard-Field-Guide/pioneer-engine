//! Dictation in the Editor (Ctrl+Space, or the mic): the menu's side of it.
//!
//! The Gateway Service reads `[dictation]` from `~/.pioneer/config` at its start, when the person has not chosen
//! dictation in the Editor itself. The menu writes that table and restarts the Gateway Service so it reads it:
//! Parakeet on this machine, downloaded by Pioneer Model Manager once the person accepts its license, or the
//! person's own speech service. No table: off.

use crate::actions::{Report, Step, wait_answers};
use crate::config::{Config, Dictation};
use crate::localmodels;
use crate::parts::Part;
use crate::paths::Home;
use crate::system;
use anyhow::Context;
use serde::Deserialize;
use std::path::PathBuf;

/// The key name a new speech service is offered.
pub const KEY: &str = "MODEL_KEY_SPEECH";

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PlanFile {
    pub file: String,
    pub source: String,
    pub size: u64,
    pub present: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PlanModel {
    pub id: String,
    pub name: String,
    pub maker: String,
    #[serde(default)]
    pub prepared_by: String,
    pub licence: String,
    pub path: PathBuf,
    pub files: Vec<PlanFile>,
}

/// `speech plan --json`: what accepting would download, and whether there is room for it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Plan {
    pub id: String,
    pub models: Vec<PlanModel>,
    pub download_bytes: u64,
    pub free_bytes: Option<u64>,
    pub ready: bool,
}

impl Plan {
    /// Every file's size, downloaded or not.
    pub fn total_bytes(&self) -> u64 {
        self.models.iter().flat_map(|m| &m.files).map(|f| f.size).sum()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct StatusModel {
    pub id: String,
    pub path: PathBuf,
    pub complete: bool,
}

/// `speech status --json`: `ready` once the current plan is accepted and every file is in place and checked.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Status {
    pub plan: String,
    pub ready: bool,
    pub models: Vec<StatusModel>,
}

/// Parakeet can run here: Pioneer Model Manager, which comes with the Memory store, is on this machine.
pub fn available(home: &Home) -> bool {
    localmodels::program(home).is_some()
}

pub fn plan(home: &Home) -> anyhow::Result<Plan> {
    serde_json::from_str(&localmodels::run(home, &["speech", "plan", "--json"])?).context("Pioneer Model Manager's speech plan is not readable")
}

pub fn status(home: &Home) -> anyhow::Result<Status> {
    serde_json::from_str(&localmodels::run(home, &["speech", "status", "--json"])?).context("Pioneer Model Manager's speech status is not readable")
}

/// The speech model's license text, from the texts the Model Manager carries (no download): its own section.
pub fn licence(home: &Home) -> anyhow::Result<String> {
    let text = localmodels::licences(home)?;
    let sections: Vec<&str> = text.split("==== ").filter(|s| s.starts_with("Parakeet")).collect();
    Ok(if sections.is_empty() { text } else { sections.iter().map(|s| format!("==== {}", s.trim_end())).collect::<Vec<_>>().join("\n\n") })
}

/// The speech model's files are on this machine (some or all), so deleting them frees space.
pub fn on_disk(home: &Home) -> bool {
    let c = Config::load(home).unwrap_or_default();
    available(home) && localmodels::data(home, &c).join("speech").is_dir()
}

/// Downloads the accepted speech plan (nothing, when every file is here and checked; the acceptance is still
/// recorded), then sets dictation to it only once the Model Manager says it is ready.
pub fn turn_on_local(home: &Home, accept: &str, progress: &mut dyn FnMut(&str)) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let c = Config::load(home)?;
    let prog = localmodels::program(home).context("Pioneer Model Manager is not on this machine; it comes with the Memory store")?;
    if let Some(why) = localmodels::fetch_shown(&prog, &["speech", "fetch", "--accept", accept], &localmodels::data(home, &c), progress)? {
        report.failed = Some(why);
        return Ok(report);
    }
    let st = status(home)?;
    let Some(model) = st.models.iter().find(|m| m.complete).filter(|_| st.ready) else {
        report.failed = Some("Parakeet download is incomplete or not accepted; dictation stayed off.".into());
        return Ok(report);
    };
    report.steps.push(Step::ok("Downloaded and checked Parakeet", localmodels::size_words(dir_bytes(&model.path))));
    progress("Turning dictation on and restarting the Editor");
    set(home, Some(Dictation::local(&model.path)), &mut report, "Dictation: Parakeet", "on this machine")?;
    Ok(report)
}

/// Sets dictation to the person's own speech service. The fields are checked by the caller.
pub fn turn_on_service(home: &Home, url: &str, model: &str, key: &str) -> anyhow::Result<Report> {
    let mut report = Report::default();
    set(home, Some(Dictation::service(url, model, key)), &mut report, "Dictation: your speech service", url)?;
    Ok(report)
}

/// Turns dictation off; with `delete`, the speech model's files and their acceptance go too.
pub fn turn_off(home: &Home, delete: bool) -> anyhow::Result<Report> {
    let mut report = Report::default();
    set(home, None, &mut report, "Dictation: off", "")?;
    if delete {
        report.steps.push(remove_files(home));
    }
    Ok(report)
}

/// `speech remove`: the speech model's folder and its acceptance, nothing else of the Model Manager's.
pub fn remove_files(home: &Home) -> Step {
    match localmodels::run(home, &["speech", "remove"]) {
        Ok(_) => Step::ok("Deleted the speech model", "Parakeet's files and your acceptance"),
        Err(e) => Step::bad("Deleting the speech model", e.to_string()),
    }
}

/// Writes `[dictation]` (or removes it), keeping what a person added to the table by hand, then restarts the
/// Gateway Service when it is on this machine, and waits for it to answer.
fn set(home: &Home, to: Option<Dictation>, report: &mut Report, label: &str, detail: &str) -> anyhow::Result<()> {
    let mut c = Config::load(home)?;
    let kept = c.dictation.as_ref().map(|d| d.extra.clone()).unwrap_or_default();
    c.dictation = to.map(|mut d| {
        d.extra = kept;
        d
    });
    c.save(home)?;
    report.steps.push(Step::ok(label, detail));
    restart_gateway(&c, report);
    Ok(())
}

/// The Gateway Service reads `[dictation]` only at its start.
pub fn restart_gateway(c: &Config, report: &mut Report) {
    if !Part::Gateway.here(c) {
        return;
    }
    if let Err(e) = system::systemctl(&["restart", Part::Gateway.unit()]) {
        report.failed = Some(format!("The Gateway Service did not restart: {e}"));
    } else if wait_answers(Part::Gateway, Part::Gateway.base_url(c), None, 60) {
        report.steps.push(Step::ok("Restarted the Editor", "ready"));
    } else {
        report.failed = Some("The Gateway Service did not come back after its restart; see Settings › Services".into());
    }
}

fn dir_bytes(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir).map(|d| d.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in `pioneer-modelmanager` for the speech commands: `speech fetch` writes the files and prints the
    /// Model Manager's lines; `speech status` reads `ready` from a file the test controls.
    pub(crate) fn fake_model_manager(home: &Home, ready: bool) {
        std::fs::create_dir_all(home.root()).unwrap();
        std::fs::write(
            home.installed_list(),
            format!("release = \"0.1.0\"\n[parts.modelmanager]\nversion = \"1\"\nprogram = \"pioneer-modelmanager\"\n\
                     [parts.modelmanager.machines.x86_64]\nurl = \"file:///x\"\nsha256 = \"{}\"\n", "0".repeat(64)),
        )
        .unwrap();
        let bin = home.part_bin("modelmanager");
        std::fs::create_dir_all(&bin).unwrap();
        let script = r#"#!/bin/sh
for a; do last="$a"; done
dir="$last/speech/parakeet-tdt-0.6b-v3"
case "$1 $2" in
"speech plan") printf '{"id":"5eec4c0ffee00001","models":[{"id":"parakeet-tdt-0.6b-v3","name":"Parakeet TDT 0.6B v3","role":"dictation","maker":"NVIDIA","prepared_by":"istupakov","licence":"CC-BY-4.0","licence_source":"x","path":"%s","files":[{"file":"vocab.txt","source":"huggingface.co","size":93939,"sha256":"x","present":false}]}],"download_bytes":93939,"free_bytes":1000000000,"licences":["CC-BY-4.0"],"ready":true}' "$dir" ;;
"speech fetch") mkdir -p "$dir" && echo vocab > "$dir/vocab.txt" && echo "file parakeet-tdt-0.6b-v3/vocab.txt 6" && echo "checked parakeet-tdt-0.6b-v3/vocab.txt" ;;
"speech status") printf '{"plan":"5eec4c0ffee00001","accepted":"5eec4c0ffee00001","accepted_at":"t","ready":%s,"models":[{"id":"parakeet-tdt-0.6b-v3","licence":"CC-BY-4.0","path":"%s","complete":%s,"files":[]}]}' "$(cat "$last/../ready")" "$dir" "$(cat "$last/../ready")" ;;
"speech remove") rm -rf "$last/speech" ;;
licences*) printf '==== Qwen (Apache-2.0)\n\nApache License\n\n==== Parakeet TDT 0.6B v3 (CC-BY-4.0), by NVIDIA\n\nAttribution 4.0 International\n' ;;
*) echo "pioneer-modelmanager: unknown" >&2; exit 2 ;;
esac
"#;
        let prog = bin.join("pioneer-modelmanager");
        std::fs::write(&prog, script).unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        set_ready(home, ready);
    }

    pub(crate) fn set_ready(home: &Home, ready: bool) {
        let c = Config::load(home).unwrap_or_default();
        std::fs::create_dir_all(c.data_dir(home, "")).unwrap();
        std::fs::write(c.data_dir(home, "ready"), if ready { "true" } else { "false" }).unwrap();
    }

    fn home() -> (tempfile::TempDir, Home) {
        let d = tempfile::tempdir().unwrap();
        let home = Home::at(d.path());
        fake_model_manager(&home, false);
        Config::default().save(&home).unwrap();
        (d, home)
    }

    #[test]
    fn nothing_is_written_to_dictation_until_the_model_manager_says_ready() {
        let (_d, home) = home();
        let r = turn_on_local(&home, "5eec4c0ffee00001", &mut |_| {}).unwrap();
        assert!(r.failed.as_deref().is_some_and(|f| f.contains("dictation stayed off")), "{r:?}");
        assert!(Config::load(&home).unwrap().dictation.is_none(), "not ready: nothing written");

        set_ready(&home, true);
        let mut seen = vec![];
        let r = turn_on_local(&home, "5eec4c0ffee00001", &mut |m| seen.push(m.to_string())).unwrap();
        assert!(r.failed.is_none(), "{r:?}");
        assert!(seen.iter().any(|m| m.starts_with("Checked parakeet-tdt-0.6b-v3/vocab.txt")), "{seen:?}");
        let d = Config::load(&home).unwrap().dictation.unwrap();
        assert_eq!(d.kind, "local");
        let folder = d.folder.unwrap();
        assert!(folder.starts_with('/') && folder.ends_with("models/speech/parakeet-tdt-0.6b-v3"), "{folder}");
    }

    #[test]
    fn turning_off_removes_the_table_and_delete_removes_the_files() {
        let (_d, home) = home();
        set_ready(&home, true);
        turn_on_local(&home, "5eec4c0ffee00001", &mut |_| {}).unwrap();
        assert!(on_disk(&home));
        let mut c = Config::load(&home).unwrap();
        c.dictation.as_mut().unwrap().extra.insert("idle_secs".into(), toml::Value::Integer(60));
        c.save(&home).unwrap();
        // switching keeps what was set by hand; turning off takes the whole table away
        turn_on_service(&home, "http://127.0.0.1:9000/v1/audio/transcriptions", "m", "").unwrap();
        let t = std::fs::read_to_string(home.config()).unwrap();
        assert!(t.contains("kind = \"service\"") && t.contains("idle_secs = 60") && !t.contains("folder"), "{t}");
        let r = turn_off(&home, false).unwrap();
        assert!(r.all_ok(), "{r:?}");
        assert!(!std::fs::read_to_string(home.config()).unwrap().contains("[dictation]"));
        assert!(on_disk(&home), "off keeps the files");
        let r = turn_off(&home, true).unwrap();
        assert!(r.all_ok(), "{r:?}");
        assert!(!on_disk(&home));
    }

    #[test]
    fn the_license_shown_is_the_speech_models_own() {
        let (_d, home) = home();
        let t = licence(&home).unwrap();
        assert!(t.contains("Attribution 4.0 International") && !t.contains("Apache License"), "{t}");
    }
}
