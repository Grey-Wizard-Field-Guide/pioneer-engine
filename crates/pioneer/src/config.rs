//! The bootstrap file, `~/.pioneer/config` (stage 1, section 1): one TOML file, owner-only (`0600`).
//! The menu writes it; every service reads it at start. Keys this menu does not know are kept as they are.

use crate::paths::Home;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub const FORMAT: i64 = 1;

fn is_empty(s: &str) -> bool {
    s.is_empty()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_format")]
    pub format: i64,
    #[serde(default = "default_data")]
    pub data: String,
    #[serde(default)]
    pub gateway: Gateway,
    #[serde(default)]
    pub datalake: Datalake,
    #[serde(default)]
    pub memory_builder: MemoryBuilder,
    #[serde(default)]
    pub seaweedfs: Seaweedfs,
    /// Pioneer's local models (Pioneer Model Manager). Written only when changed from the default.
    #[serde(default, skip_serializing_if = "Models::is_default")]
    pub models: Models,
    /// The Editor's dictation, as the menu set it up: read by the Gateway Service at start when the person has
    /// not chosen one in the Editor. Absent: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictation: Option<Dictation>,
    /// Keys from a newer layout, kept untouched.
    #[serde(flatten)]
    pub extra: toml::Table,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gateway {
    #[serde(default)]
    pub here: bool,
    #[serde(default, skip_serializing_if = "is_empty")]
    pub address: String,
    #[serde(default = "gateway_port")]
    pub port: u16,
    #[serde(default)]
    pub reachable: bool,
    /// The mailbox folder the Gateway Service watches and delivers into chats. Empty (the default, not written):
    /// `<data>/mailbox`.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub mailbox: String,
    /// The pool projects' services take their ports from, "first-last". Empty (the default, not written):
    /// [`SERVICE_PORTS`].
    #[serde(default, skip_serializing_if = "is_empty")]
    pub service_ports: String,
    #[serde(flatten)]
    pub extra: toml::Table,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Datalake {
    #[serde(default)]
    pub here: bool,
    #[serde(default, skip_serializing_if = "is_empty")]
    pub address: String,
    #[serde(default = "datalake_port")]
    pub port: u16,
    #[serde(default)]
    pub reachable: bool,
    /// The person's own bucket in SeaweedFS: one per person, written by a fresh install.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub bucket: String,
    /// The store's namespace inside that bucket.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub namespace: String,
    /// The plain S3 bucket beside it for the files the store keeps (screenshots, pictures, documents), so any S3
    /// tool reads them straight from SeaweedFS: `<bucket>-assets` unless set.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub assets_bucket: String,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// The services pool a release uses when `gateway.service_ports` is unset. Pioneer's own services sit at
/// 8700-8706 (8706: the local models); 8707-8719 stay free for more of them.
pub const SERVICE_PORTS: (u16, u16) = (8720, 8899);

/// Reads a "first-last" port range: both 1024 to 65535, first not above last.
pub fn parse_port_range(text: &str) -> anyhow::Result<(u16, u16)> {
    let bad = || anyhow::anyhow!("service_ports is \"{text}\"; write it as first-last, e.g. \"8720-8899\"");
    let (a, b) = text.trim().split_once('-').ok_or_else(bad)?;
    let (a, b): (u16, u16) = (a.trim().parse().map_err(|_| bad())?, b.trim().parse().map_err(|_| bad())?);
    if a < 1024 || a > b {
        return Err(bad());
    }
    Ok((a, b))
}

/// The store's namespace a fresh install writes (the store's own default).
pub const NAMESPACE: &str = "lance";

/// One bucket per person: `pioneer-<user>`, in the letters SeaweedFS and the store accept (lower case letters,
/// digits and `-`, not ending in `-`, at most 63).
pub fn bucket_for(user: &str) -> String {
    let mut b = String::from("pioneer-");
    for c in user.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            b.push(c);
        } else if !b.ends_with('-') {
            b.push('-');
        }
    }
    let mut b: String = b.chars().take(63).collect();
    while b.ends_with('-') {
        b.pop();
    }
    if b == "pioneer" { "pioneer-person".into() } else { b }
}

/// The files' bucket for a table bucket: `<bucket>-assets`, the base cut to 56 so the name stays within S3's 63.
pub fn assets_bucket_for(bucket: &str) -> String {
    let mut base: String = bucket.chars().take(56).collect();
    while base.ends_with('-') {
        base.pop();
    }
    format!("{base}-assets")
}

impl Datalake {
    /// The files' bucket this machine uses: the one written in the config, else `<bucket>-assets`.
    pub fn assets_bucket(&self) -> String {
        if self.assets_bucket.is_empty() { assets_bucket_for(&self.bucket) } else { self.assets_bucket.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemoryBuilder {
    #[serde(default)]
    pub here: bool,
    #[serde(default, skip_serializing_if = "is_empty")]
    pub address: String,
    #[serde(default = "memory_builder_port")]
    pub port: u16,
    #[serde(default)]
    pub reachable: bool,
    #[serde(flatten)]
    pub extra: toml::Table,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seaweedfs {
    #[serde(default = "s3_port")]
    pub s3_port: u16,
    #[serde(default = "catalog_port")]
    pub catalog_port: u16,
    #[serde(default = "admin_port")]
    pub admin_port: u16,
    #[serde(flatten)]
    pub extra: toml::Table,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Models {
    /// The port the local models answer on, on this machine only.
    #[serde(default = "models_port")]
    pub port: u16,
    /// Run on the processor even though a graphics card was found (the person chose it after the card could
    /// not be used).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cpu: bool,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// `[dictation]`: `kind = "local"` with the model's folder, or `kind = "service"` with a speech service's address,
/// model and the name of its key (its value lives in `~/.pioneer/secrets`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dictation {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
    /// Anything else in the table (`idle_secs`, set by hand), kept untouched.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Dictation {
    pub fn local(folder: &std::path::Path) -> Dictation {
        Dictation { kind: "local".into(), folder: Some(folder.display().to_string()), url: None, model: None, key_env: None, extra: toml::Table::new() }
    }
    pub fn service(url: &str, model: &str, key_env: &str) -> Dictation {
        Dictation {
            kind: "service".into(),
            folder: None,
            url: Some(url.into()),
            model: Some(model.into()),
            key_env: Some(key_env.into()),
            extra: toml::Table::new(),
        }
    }
}

impl Models {
    fn is_default(&self) -> bool {
        *self == Models::default()
    }
}

fn models_port() -> u16 {
    8706
}

fn default_format() -> i64 {
    FORMAT
}
fn default_data() -> String {
    "~/.pioneer/data".into()
}
fn gateway_port() -> u16 {
    8700
}
fn datalake_port() -> u16 {
    8701
}
fn memory_builder_port() -> u16 {
    8702
}
fn s3_port() -> u16 {
    8703
}
fn catalog_port() -> u16 {
    8704
}
fn admin_port() -> u16 {
    8705
}

impl Default for Config {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
impl Default for Gateway {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
impl Default for Datalake {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
impl Default for MemoryBuilder {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
impl Default for Seaweedfs {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
impl Default for Models {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}

impl Config {
    pub fn parse(text: &str) -> anyhow::Result<Config> {
        Ok(toml::from_str(text)?)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("the bootstrap file always serialises")
    }

    /// Reads `~/.pioneer/config`; a missing file is the defaults (nothing installed).
    pub fn load(home: &Home) -> anyhow::Result<Config> {
        let path = home.config();
        match std::fs::read_to_string(&path) {
            Ok(text) => Config::parse(&text).with_context(|| format!("{} is not valid", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn exists(home: &Home) -> bool {
        home.config().exists()
    }

    /// Writes `~/.pioneer/config`, owner-only, in one step (a reader never sees half a file).
    pub fn save(&self, home: &Home) -> anyhow::Result<()> {
        write_private(&home.config(), self.to_toml().as_bytes())
    }

    /// `<data>/<part>`, with `~/` expanded.
    pub fn data_dir(&self, home: &Home, folder: &str) -> std::path::PathBuf {
        home.expand(&self.data).join(folder)
    }

    /// The mailbox folder: `gateway.mailbox` when set, else `<data>/mailbox`; `~/` expanded.
    pub fn mailbox_dir(&self, home: &Home) -> std::path::PathBuf {
        if self.gateway.mailbox.is_empty() {
            self.data_dir(home, "mailbox")
        } else {
            home.expand(&self.gateway.mailbox)
        }
    }

    /// The services pool: `gateway.service_ports` when set, else [`SERVICE_PORTS`].
    pub fn service_pool(&self) -> anyhow::Result<(u16, u16)> {
        if self.gateway.service_ports.is_empty() {
            Ok(SERVICE_PORTS)
        } else {
            parse_port_range(&self.gateway.service_ports)
        }
    }

    /// Pioneer's own service ports, by the name the menu shows.
    pub fn own_ports(&self) -> [(&'static str, u16); 7] {
        [
            ("Editor", self.gateway.port),
            ("Memory store", self.datalake.port),
            ("Memory builder", self.memory_builder.port),
            ("SeaweedFS S3", self.seaweedfs.s3_port),
            ("SeaweedFS catalog", self.seaweedfs.catalog_port),
            ("SeaweedFS admin", self.seaweedfs.admin_port),
            ("Local models", self.models.port),
        ]
    }

    /// Fails when one of Pioneer's own ports falls inside the services pool, naming it.
    pub fn check_service_pool(&self) -> anyhow::Result<()> {
        let (a, b) = self.service_pool()?;
        for (name, p) in self.own_ports() {
            if (a..=b).contains(&p) {
                anyhow::bail!("{name}'s port {p} is inside the services pool {a}-{b}; choose a port outside it");
            }
        }
        Ok(())
    }

    pub fn nothing_here(&self) -> bool {
        !self.gateway.here && !self.datalake.here && !self.memory_builder.here
    }
}

/// Writes a file readable only by its owner (`0600`), creating its folder (`0700`) if needed. The new
/// content goes to a temporary file first and is renamed over the old one.
pub fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let dir = path.parent().context("a file has a folder")?;
    if !dir.exists() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let tmp = dir.join(format!(
        ".{}.new",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    let _ = std::fs::remove_file(&tmp);
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("cannot write {}", tmp.display()))?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

/// True when a file can be read or written by anyone but its owner.
pub fn readable_by_others(path: &Path) -> anyhow::Result<bool> {
    let mode = std::fs::metadata(path)?.permissions().mode();
    Ok(mode & 0o077 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGREED_EXAMPLE: &str = r#"format = 1
data = "~/.pioneer/data"

[gateway]
here = true
port = 8700
reachable = false

[datalake]
here = true
port = 8701
reachable = false

[memory_builder]
here = true
port = 8702
reachable = false

[seaweedfs]
s3_port = 8703
catalog_port = 8704
admin_port = 8705
"#;

    #[test]
    fn the_shipped_example_is_the_defaults() {
        let shipped = Config::parse(include_str!("../../../examples/config.example")).unwrap();
        assert_eq!(shipped, Config::parse(AGREED_EXAMPLE).unwrap());
    }

    #[test]
    fn defaults_are_stage_one() {
        let c = Config::default();
        assert_eq!(c.format, 1);
        assert_eq!(c.data, "~/.pioneer/data");
        assert_eq!(
            (c.gateway.port, c.datalake.port, c.memory_builder.port),
            (8700, 8701, 8702)
        );
        assert_eq!(
            (c.seaweedfs.s3_port, c.seaweedfs.catalog_port, c.seaweedfs.admin_port),
            (8703, 8704, 8705)
        );
        assert!(!c.gateway.reachable && !c.datalake.reachable && !c.memory_builder.reachable);
        assert!(c.nothing_here());
    }

    #[test]
    fn mailbox_defaults_inside_the_data_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path());
        let mut c = Config::default();
        assert_eq!(c.mailbox_dir(&home), home.expand("~/.pioneer/data/mailbox"));
        assert!(!c.to_toml().contains("mailbox"));
        c.data = "/srv/pioneer".into();
        assert_eq!(c.mailbox_dir(&home), std::path::PathBuf::from("/srv/pioneer/mailbox"));
        c.gateway.mailbox = "~/mail".into();
        assert_eq!(c.mailbox_dir(&home), home.expand("~/mail"));
        assert!(c.to_toml().contains("[gateway]\nhere = false\nport = 8700\nreachable = false\nmailbox = \"~/mail\""));
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn service_pool_defaults_and_overlaps() {
        let mut c = Config::default();
        assert_eq!(c.service_pool().unwrap(), (8720, 8899));
        assert!(!c.to_toml().contains("service_ports"));
        c.check_service_pool().unwrap();
        c.gateway.service_ports = "8440-8599".into();
        assert_eq!(c.service_pool().unwrap(), (8440, 8599));
        assert!(c.to_toml().contains("service_ports = \"8440-8599\""));
        c.datalake.port = 8500;
        let e = c.check_service_pool().unwrap_err().to_string();
        assert!(e.contains("Memory store's port 8500"), "{e}");
        for bad in ["8599-8440", "80-90", "8440", "a-b", "8440-70000"] {
            assert!(parse_port_range(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn writes_the_agreed_example_exactly() {
        let mut c = Config::default();
        c.gateway.here = true;
        c.datalake.here = true;
        c.memory_builder.here = true;
        assert_eq!(c.to_toml(), AGREED_EXAMPLE);
        assert_eq!(Config::parse(AGREED_EXAMPLE).unwrap(), c);
    }

    #[test]
    fn gateway_only_machine_names_the_datalake_address() {
        let mut c = Config::default();
        c.gateway.here = true;
        c.datalake.address = "http://datalake-box:8701".into();
        let text = c.to_toml();
        assert!(text.contains("[datalake]\nhere = false\naddress = \"http://datalake-box:8701\""));
    }

    #[test]
    fn keeps_keys_it_does_not_know() {
        let text = format!("{AGREED_EXAMPLE}\n[later]\nthing = 3\n").replace(
            "[datalake]\n",
            "[datalake]\nnew_switch = true\n",
        );
        let c = Config::parse(&text).unwrap();
        let again = c.to_toml();
        assert!(again.contains("new_switch = true"));
        assert!(again.contains("[later]\nthing = 3"));
    }

    #[test]
    fn an_old_file_with_agent_settings_still_loads() {
        // Early test builds wrote [gateway.acp]; nothing reads it now, and it is kept as an unknown key.
        let old = AGREED_EXAMPLE.replace(
            "[datalake]\n",
            "[gateway.acp]\ncodex = true\nclaude = true\nclaude_licence_date = \"2026-11-08T10:00:00Z\"\nclaude_licence_sdk = \"0.2.1\"\n\n[datalake]\n",
        );
        let c = Config::parse(&old).unwrap();
        assert!(c.gateway.here && c.datalake.here && c.memory_builder.here);
        let again = c.to_toml();
        assert!(again.contains("[gateway.acp]\n") && again.contains("claude_licence_sdk = \"0.2.1\""), "{again}");
        assert_eq!(Config::parse(&again).unwrap(), c);
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        std::fs::create_dir_all(home.root()).unwrap();
        std::fs::write(home.config(), &old).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
    }

    #[test]
    fn saves_owner_only_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        assert_eq!(Config::load(&home).unwrap(), Config::default());
        let mut c = Config::default();
        c.datalake.here = true;
        c.datalake.reachable = true;
        c.save(&home).unwrap();
        let mode = std::fs::metadata(home.config()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dmode = std::fs::metadata(home.root()).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700);
        assert!(!readable_by_others(&home.config()).unwrap());
        assert_eq!(Config::load(&home).unwrap(), c);
        // A second save replaces the file and stays owner-only.
        c.datalake.reachable = false;
        c.save(&home).unwrap();
        assert_eq!(Config::load(&home).unwrap(), c);
        let mode = std::fs::metadata(home.config()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn one_bucket_per_person() {
        assert_eq!(bucket_for("person"), "pioneer-person");
        assert_eq!(bucket_for("Jo.Smith_2"), "pioneer-jo-smith-2");
        assert_eq!(bucket_for("ünï"), "pioneer-n");
        assert_eq!(bucket_for(""), "pioneer-person");
        assert!(bucket_for(&"x".repeat(100)).len() <= 63);
    }

    #[test]
    fn the_files_bucket_sits_beside_the_table_bucket_within_63() {
        assert_eq!(assets_bucket_for("pioneer-person"), "pioneer-person-assets");
        let long = bucket_for(&"x".repeat(100));
        assert_eq!(long.len(), 63);
        let a = assets_bucket_for(&long);
        assert_eq!(a.len(), 63);
        assert!(a.ends_with("-assets") && a.starts_with("pioneer-xxx"));
        // A cut that lands on a '-' does not leave "--assets".
        let dash = format!("pioneer-{}-yy", "x".repeat(47));
        assert_eq!(dash.chars().nth(55), Some('-'));
        assert!(!assets_bucket_for(&dash).contains("--"));
        let mut d = Datalake { bucket: "pioneer-person".into(), ..toml::from_str("").unwrap() };
        assert_eq!(d.assets_bucket(), "pioneer-person-assets");
        d.assets_bucket = "chosen".into();
        assert_eq!(d.assets_bucket(), "chosen");
        let mut c = Config::default();
        c.datalake.here = true;
        c.datalake.bucket = bucket_for("person");
        c.datalake.namespace = NAMESPACE.into();
        let text = c.to_toml();
        assert!(text.contains("[datalake]\nhere = true\nport = 8701\nreachable = false\nbucket = \"pioneer-person\"\nnamespace = \"lance\""), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn data_dir_expands_home() {
        let home = Home::at("/home/someone");
        let c = Config::default();
        assert_eq!(
            c.data_dir(&home, "datalake"),
            std::path::PathBuf::from("/home/someone/.pioneer/data/datalake")
        );
    }

    #[test]
    fn dictation_is_written_as_the_gateway_reads_it_and_kept_when_set_by_hand() {
        let mut c = Config::default();
        assert!(!c.to_toml().contains("[dictation]"), "absent means off");
        c.dictation = Some(Dictation::local(std::path::Path::new("/home/someone/.pioneer/data/models/speech/parakeet-tdt-0.6b-v3")));
        assert!(c.to_toml().contains("[dictation]\nkind = \"local\"\nfolder = \"/home/someone/.pioneer/data/models/speech/parakeet-tdt-0.6b-v3\"\n"));
        c.dictation = Some(Dictation::service("https://s.example/v1/audio/transcriptions", "whisper-1", "MODEL_KEY_SPEECH"));
        let t = c.to_toml();
        assert!(t.contains("kind = \"service\"") && t.contains("key_env = \"MODEL_KEY_SPEECH\"") && !t.contains("folder"));
        let by_hand = Config::parse("[dictation]\nkind = \"local\"\nfolder = \"/m\"\nidle_secs = 0\n").unwrap();
        assert!(by_hand.to_toml().contains("idle_secs = 0"), "a value set by hand survives a save");
    }
}
