//! The version list, `<release>.toml`: one tested set. Each piece's version, where to download it per
//! machine type, and its checksum. The install reads only this file and refuses a download that does not
//! match it.
//!
//! ```toml
//! release = "0.1.0"
//! latest = "https://…/latest.toml"      # where Update looks for the newest list
//!
//! [parts.gateway]
//! version = "…"
//! program = "agent-chat-host"           # the program the service file runs, inside the part's folder
//! args = []
//! [parts.gateway.machines.x86_64]       # machine type: `uname -m`, or `<uname -m>-<graphics>` for a variant
//! url = "https://…"                     # https://, http:// or file://; a .tar.gz or .tar.zst is unpacked
//! sha256 = "…"
//! root = "…"                            # optional: the archive's one top folder, whose insides are the part's folder
//!
//! [parts.datalake]                      # a part whose release ships its own service file and Python environment
//! version = "0.1.0"
//! folder = "datalake"                   # its folder under ~/.pioneer/bin (the piece's name by default)
//! program = "bin/datalake"
//! unit = "systemd/pioneer-datalake.service"   # the service file it ships, copied as it is
//! uv_project = "inputs/tools"           # Install runs `uv sync --frozen --project <folder>/<uv_project>`
//!                                       # (the Python is the project's own pin: requires-python, .python-version)
//!
//! [parts.uv]                            # Astral's uv, for the Python environments above
//! version = "0.13.7"
//! folder = ".uv"
//! program = "uv"
//! links = ["uv", "uvx"]                 # linked as ~/.pioneer/bin/uv and ~/.pioneer/bin/uvx
//! ```

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VersionList {
    pub release: String,
    #[serde(default)]
    pub latest: String,
    pub parts: BTreeMap<String, Piece>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub version: String,
    /// The program the service file starts, a path inside the part's folder.
    #[serde(default)]
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// A placeholder standing in for a service that has no release yet.
    #[serde(default)]
    pub stand_in: bool,
    /// Its folder under `~/.pioneer/bin`; the piece's name when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// The service file the release ships inside its folder, copied as it is; empty: the menu writes one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// The Python project inside its folder that Install makes an environment for with `uv sync --frozen`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uv_project: String,
    /// Programs inside its folder linked by name into `~/.pioneer/bin`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    pub machines: BTreeMap<String, Artifact>,
}

impl Piece {
    /// Its folder's name under `~/.pioneer/bin`.
    pub fn folder_name<'a>(&'a self, piece: &'a str) -> &'a str {
        if self.folder.is_empty() { piece } else { &self.folder }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub url: String,
    pub sha256: String,
    /// The archive's one top folder: its insides become the part's folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub root: String,
}

impl VersionList {
    pub fn parse(text: &str) -> anyhow::Result<VersionList> {
        let list: VersionList = toml::from_str(text)?;
        for (name, piece) in &list.parts {
            for (what, path) in [("folder", &piece.folder), ("program", &piece.program), ("unit", &piece.unit), ("uv_project", &piece.uv_project)] {
                if !inside(path) {
                    bail!("{name}: {what} must be a path inside its folder");
                }
            }
            if piece.folder.contains('/') {
                bail!("{name}: folder is one name under ~/.pioneer/bin");
            }
            for l in &piece.links {
                if !inside(l) || l.is_empty() {
                    bail!("{name}: each link is a program inside its folder");
                }
            }
            for (machine, a) in &piece.machines {
                if !inside(&a.root) || a.root.contains('/') {
                    bail!("{name} for {machine}: root is the archive's one top folder");
                }
                if a.sha256.len() != 64 || !a.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                    bail!("{name} for {machine}: sha256 is not 64 hex digits");
                }
                if !(a.url.starts_with("https://")
                    || a.url.starts_with("http://")
                    || a.url.starts_with("file://"))
                {
                    bail!("{name} for {machine}: the address must start https://, http:// or file://");
                }
            }
        }
        Ok(list)
    }

    /// The download for one piece on this machine: its graphics variant first, then the plain machine type.
    pub fn artifact(&self, piece: &str, machine: &Machine) -> anyhow::Result<&Artifact> {
        let p = self
            .parts
            .get(piece)
            .with_context(|| format!("the version list has no {piece}"))?;
        for key in machine.keys() {
            if let Some(a) = p.machines.get(&key) {
                return Ok(a);
            }
        }
        bail!(
            "the version list has no {piece} for {} (it has: {})",
            machine.arch,
            p.machines.keys().cloned().collect::<Vec<_>>().join(", ")
        )
    }
}

/// A relative path that stays inside its folder (empty is fine).
fn inside(p: &str) -> bool {
    !p.starts_with('/') && !p.split('/').any(|c| c == "..")
}

/// This machine's type, as the version list names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    pub os: String,
    pub arch: String,
    pub graphics: Option<String>,
}

impl Machine {
    pub fn this() -> Machine {
        let graphics = if Path::new("/proc/driver/nvidia/version").exists() {
            Some("cuda".to_string())
        } else {
            None
        };
        Machine {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            graphics,
        }
    }

    pub fn keys(&self) -> Vec<String> {
        let mut k = Vec::new();
        if let Some(g) = &self.graphics {
            k.push(format!("{}-{g}", self.arch));
        }
        k.push(self.arch.clone());
        k
    }

    pub fn describe(&self) -> String {
        let os = match self.os.as_str() {
            "linux" => "Linux",
            o => o,
        };
        format!("{os}, {}", self.arch)
    }
}

/// Reads a version list from a file:// or http(s):// address, or a plain path.
pub fn read_list(location: &str) -> anyhow::Result<(VersionList, String)> {
    let dir = tempdir_in(&std::env::temp_dir())?;
    let path = dir.join("list.toml");
    fetch(location, &path)?;
    let text = std::fs::read_to_string(&path)?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok((
        VersionList::parse(&text).with_context(|| format!("the version list at {location} is not valid"))?,
        text,
    ))
}

/// Copies a download to `dest`: file:// and plain paths are read directly; http(s) goes through curl,
/// which the one install line already needs.
pub fn fetch(url: &str, dest: &Path) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        let status = std::process::Command::new("curl")
            .args(curl_args(url, dest))
            .status()
            .context("curl is needed to download")?;
        if !status.success() {
            bail!("the download from {url} failed");
        }
        return Ok(());
    }
    let src = url.strip_prefix("file://").unwrap_or(url);
    std::fs::copy(src, dest).with_context(|| format!("cannot read {src}"))?;
    Ok(())
}

/// curl's arguments for one download. An https:// address stays on https through every redirect; an http://
/// address (a test mirror) is fetched as given.
fn curl_args(url: &str, dest: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["-fsSL", "--retry", "2"].map(Into::into).to_vec();
    if url.starts_with("https://") {
        args.extend(["--proto", "=https", "--proto-redir", "=https"].map(Into::into));
    }
    args.push("-o".into());
    args.push(dest.into());
    args.push(url.into());
    args
}

pub fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

#[derive(Debug)]
pub struct Mismatch {
    pub piece: String,
}
impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}'s download does not match the checksum in the version list", self.piece)
    }
}
impl std::error::Error for Mismatch {}

/// Downloads one piece into `stage/<piece>/`, checks it against the version list, and unpacks a .tar.gz.
/// On a mismatch the downloaded file is deleted and a [`Mismatch`] is returned.
pub fn download_piece(
    list: &VersionList,
    piece: &str,
    machine: &Machine,
    stage: &Path,
) -> anyhow::Result<PathBuf> {
    let art = list.artifact(piece, machine)?;
    let p = &list.parts[piece];
    let folder = stage.join(piece);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)?;
    let name = art.url.rsplit('/').next().unwrap_or("download").to_string();
    let file = stage.join(format!("{piece}.download"));
    fetch(&art.url, &file)?;
    let got = sha256_file(&file)?;
    if !got.eq_ignore_ascii_case(&art.sha256) {
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(&folder);
        return Err(Mismatch { piece: piece.to_string() }.into());
    }
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") || name.ends_with(".tar.zst") {
        let into = if art.root.is_empty() { folder.clone() } else { stage.join(format!("{piece}.unpack")) };
        let _ = std::fs::remove_dir_all(&into);
        std::fs::create_dir_all(&into)?;
        if name.ends_with(".tar.zst") {
            unpack_tar_zst(&file, &into).with_context(|| format!("{piece}'s download could not be unpacked"))?;
        } else {
            let status = std::process::Command::new("tar")
                .arg("-xzf")
                .arg(&file)
                .arg("-C")
                .arg(&into)
                .status()
                .context("tar is needed to unpack")?;
            if !status.success() {
                bail!("{piece}'s download could not be unpacked");
            }
        }
        if !art.root.is_empty() {
            let top = into.join(&art.root);
            if !top.is_dir() {
                bail!("{piece}'s download has no {} folder", art.root);
            }
            std::fs::remove_dir_all(&folder)?;
            std::fs::rename(&top, &folder)?;
            let _ = std::fs::remove_dir_all(&into);
        }
        std::fs::remove_file(&file)?;
    } else {
        let program = if p.program.is_empty() { name } else { p.program.clone() };
        std::fs::rename(&file, folder.join(&program))?;
    }
    for (what, path) in [("service file", &p.unit), ("Python project", &p.uv_project)] {
        if !path.is_empty() && !folder.join(path).exists() {
            bail!("{piece}'s download has no {what} {path}");
        }
    }
    if !p.program.is_empty() {
        let prog = folder.join(&p.program);
        if !prog.exists() {
            bail!("{piece}'s download has no {}", p.program);
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(folder)
}

/// Unpacks a zstd-compressed tar into `into` (one or more zstd frames), refusing any entry that would land
/// outside it.
pub fn unpack_tar_zst(file: &Path, into: &Path) -> anyhow::Result<()> {
    use std::io::BufRead;
    let tar_path = into.join(".archive.tar");
    {
        let mut src = std::io::BufReader::new(std::fs::File::open(file)?);
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tar_path)?);
        while !src.fill_buf()?.is_empty() {
            let mut frame = ruzstd::decoding::StreamingDecoder::new(&mut src)
                .map_err(|e| anyhow::anyhow!("not a zstd archive: {e}"))?;
            std::io::copy(&mut frame, &mut out)?;
        }
        std::io::Write::flush(&mut out)?;
    }
    let result = (|| -> anyhow::Result<()> {
        let mut archive = tar::Archive::new(std::fs::File::open(&tar_path)?);
        archive.set_preserve_permissions(true);
        archive.set_overwrite(true);
        for entry in archive.entries()? {
            let mut entry = entry?;
            if !entry.unpack_in(into)? {
                bail!("the archive has a path outside its folder: {}", entry.path()?.display());
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&tar_path);
    result
}

/// A new empty folder inside `base`.
pub fn tempdir_in(base: &Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(base)?;
    for i in 0..1000u32 {
        let d = base.join(format!(".pioneer-{}-{i}", std::process::id()));
        if std::fs::create_dir(&d).is_ok() {
            return Ok(d);
        }
    }
    bail!("cannot make a working folder in {}", base.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_https_download_stays_on_https_and_a_test_mirror_is_fetched_as_given() {
        let words = |url: &str| -> Vec<String> {
            curl_args(url, Path::new("/tmp/x")).iter().map(|a| a.to_string_lossy().into_owned()).collect()
        };
        let https = words("https://example.org/list.toml");
        assert_eq!(https, ["-fsSL", "--retry", "2", "--proto", "=https", "--proto-redir", "=https", "-o", "/tmp/x",
                           "https://example.org/list.toml"]);
        let http = words("http://127.0.0.1:9000/list.toml");
        assert_eq!(http, ["-fsSL", "--retry", "2", "-o", "/tmp/x", "http://127.0.0.1:9000/list.toml"]);
    }

    fn sample(sha: &str, url: &str) -> String {
        format!(
            r#"release = "0.1.0"
latest = "file:///nowhere/latest.toml"

[parts.gateway]
version = "standin-0.1.0"
program = "pioneer-standin"
args = ["--part", "gateway"]
stand_in = true

[parts.gateway.machines.x86_64]
url = "{url}"
sha256 = "{sha}"

[parts.gateway.machines.x86_64-cuda]
url = "{url}"
sha256 = "{sha}"
"#
        )
    }

    const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    #[test]
    fn parses_and_picks_the_machine_type() {
        let list = VersionList::parse(&sample(ZEROS, "file:///x/standin")).unwrap();
        assert_eq!(list.release, "0.1.0");
        let p = &list.parts["gateway"];
        assert!(p.stand_in);
        assert_eq!(p.args, vec!["--part", "gateway"]);
        let plain = Machine { os: "linux".into(), arch: "x86_64".into(), graphics: None };
        let cuda = Machine { graphics: Some("cuda".into()), ..plain.clone() };
        let arm = Machine { arch: "aarch64".into(), ..plain.clone() };
        assert!(list.artifact("gateway", &plain).is_ok());
        assert_eq!(cuda.keys(), vec!["x86_64-cuda", "x86_64"]);
        assert!(list.artifact("gateway", &cuda).is_ok());
        let err = list.artifact("gateway", &arm).unwrap_err().to_string();
        assert!(err.contains("no gateway for aarch64"), "{err}");
        assert!(list.artifact("datalake", &plain).is_err());
    }

    #[test]
    fn refuses_a_bad_checksum_or_address() {
        assert!(VersionList::parse(&sample("abc", "file:///x")).is_err());
        assert!(VersionList::parse(&sample(ZEROS, "ftp://x")).is_err());
    }

    #[test]
    fn checks_the_download_and_installs_nothing_on_a_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("pioneer-standin");
        std::fs::write(&src, b"#!/bin/sh\necho stand-in\n").unwrap();
        let good = sha256_file(&src).unwrap();
        assert_eq!(good.len(), 64);
        let machine = Machine { os: "linux".into(), arch: "x86_64".into(), graphics: None };
        let url = format!("file://{}", src.display());

        let stage = dir.path().join("stage");
        let list = VersionList::parse(&sample(&good, &url)).unwrap();
        let folder = download_piece(&list, "gateway", &machine, &stage).unwrap();
        let prog = folder.join("pioneer-standin");
        assert_eq!(std::fs::read(&prog).unwrap(), std::fs::read(&src).unwrap());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&prog).unwrap().permissions().mode() & 0o777, 0o755);

        let bad = VersionList::parse(&sample(ZEROS, &url)).unwrap();
        let stage2 = dir.path().join("stage2");
        let err = download_piece(&bad, "gateway", &machine, &stage2).unwrap_err();
        assert!(err.downcast_ref::<Mismatch>().is_some());
        assert!(!stage2.join("gateway").exists());
        assert!(!stage2.join("gateway.download").exists());
    }

    #[test]
    fn unpacks_a_tarball() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        std::fs::write(inner.join("weed"), b"binary").unwrap();
        let tgz = dir.path().join("linux_amd64.tar.gz");
        assert!(
            std::process::Command::new("tar")
                .arg("-czf")
                .arg(&tgz)
                .arg("-C")
                .arg(&inner)
                .arg("weed")
                .status()
                .unwrap()
                .success()
        );
        let sha = sha256_file(&tgz).unwrap();
        let text = format!(
            "release = \"0.1.0\"\n[parts.seaweedfs]\nversion = \"4.52\"\nprogram = \"weed\"\n[parts.seaweedfs.machines.x86_64]\nurl = \"file://{}\"\nsha256 = \"{sha}\"\n",
            tgz.display()
        );
        let list = VersionList::parse(&text).unwrap();
        let machine = Machine { os: "linux".into(), arch: "x86_64".into(), graphics: None };
        let folder = download_piece(&list, "seaweedfs", &machine, &dir.path().join("s")).unwrap();
        assert_eq!(std::fs::read(folder.join("weed")).unwrap(), b"binary");
    }

    #[test]
    fn unpacks_a_zstd_archive_into_the_named_folder() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("datalake/bin")).unwrap();
        std::fs::create_dir_all(src.join("datalake/systemd")).unwrap();
        std::fs::write(src.join("datalake/bin/datalake"), b"program").unwrap();
        std::fs::write(src.join("datalake/systemd/pioneer-datalake.service"), b"[Service]\n").unwrap();
        let tzst = dir.path().join("datalake-0.1.0-x86_64.tar.zst");
        assert!(
            std::process::Command::new("tar")
                .args(["--zstd", "-cf"])
                .arg(&tzst)
                .arg("-C")
                .arg(&src)
                .arg("datalake")
                .status()
                .unwrap()
                .success()
        );
        let sha = sha256_file(&tzst).unwrap();
        let text = format!(
            "release = \"0.1.0\"\n[parts.datalake]\nversion = \"0.1.0\"\nfolder = \"datalake\"\nprogram = \"bin/datalake\"\nunit = \"systemd/pioneer-datalake.service\"\n\
             [parts.datalake.machines.x86_64]\nurl = \"file://{}\"\nsha256 = \"{sha}\"\nroot = \"datalake\"\n",
            tzst.display()
        );
        let list = VersionList::parse(&text).unwrap();
        let machine = Machine { os: "linux".into(), arch: "x86_64".into(), graphics: None };
        let stage = dir.path().join("stage");
        let folder = download_piece(&list, "datalake", &machine, &stage).unwrap();
        assert_eq!(std::fs::read(folder.join("bin/datalake")).unwrap(), b"program");
        assert!(folder.join("systemd/pioneer-datalake.service").exists());
        assert!(!folder.join("datalake").exists(), "the root folder's insides are the part's folder");
        // An archive without the named root is refused.
        let wrong = text.replace("root = \"datalake\"", "root = \"other\"");
        let list = VersionList::parse(&wrong).unwrap();
        let err = download_piece(&list, "datalake", &machine, &dir.path().join("s2")).unwrap_err();
        assert!(err.to_string().contains("no other folder"), "{err}");
    }

    #[test]
    fn refuses_paths_outside_the_folder() {
        let base = "release = \"0.1.0\"\n[parts.x]\nversion = \"1\"\n";
        let m = "[parts.x.machines.x86_64]\nurl = \"file:///x\"\nsha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\n";
        assert!(VersionList::parse(&format!("{base}program = \"../x\"\n{m}")).is_err());
        assert!(VersionList::parse(&format!("{base}unit = \"/etc/x\"\n{m}")).is_err());
        assert!(VersionList::parse(&format!("{base}folder = \"a/b\"\n{m}")).is_err());
        assert!(VersionList::parse(&format!("{base}{m}root = \"../up\"\n")).is_err());
        assert!(VersionList::parse(&format!("{base}uv_project = \"inputs/tools\"\nlinks = [\"uv\"]\n{m}")).is_ok());
    }

    /// The suggestions the installer supplies, held to the rules the Datalake Service checks them by when it
    /// opens its list: a known task type, a protocol it knows, an http(s) address, a model, a key named
    /// MODEL_KEY_* or none, and billed said.
    #[test]
    fn the_suggestions_follow_memorys_rules() {
        let doc: toml::Table = include_str!("../../../versions/suggestions-0.1.0.toml").parse().unwrap();
        let s = doc["models"]["suggestions"].as_table().unwrap();
        let tasks = ["narrator", "summarizer", "titler", "embedder", "node_miner"];
        assert_eq!(s.keys().collect::<Vec<_>>(), ["narrator", "summarizer", "titler"]);
        for (task, v) in s {
            assert!(tasks.contains(&task.as_str()), "{task}");
            let v = v.as_table().unwrap();
            assert!(["chat", "embeddings", "gliner2-api"].contains(&v["protocol"].as_str().unwrap()));
            assert!(v["url"].as_str().unwrap().starts_with("http://127.0.0.1:11434/"));
            assert!(!v["model"].as_str().unwrap().trim().is_empty());
            let k = v["key_env"].as_str().unwrap();
            assert!(k.is_empty() || crate::secrets::model_key_name(k), "{k}");
            assert_eq!(v["billed"].as_bool(), Some(true), "a writer through Ollama's cloud is billed");
            let fields: Vec<&str> = v.keys().map(String::as_str).collect();
            assert_eq!(fields.len(), 5, "{fields:?}");
        }
    }

    #[test]
    fn sha256_of_known_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("abc");
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(
            sha256_file(&f).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
