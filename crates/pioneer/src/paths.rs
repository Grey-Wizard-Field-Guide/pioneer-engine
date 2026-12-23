//! Where everything lives on this machine: `~/.pioneer/` holds the bootstrap
//! file, the secrets, the programs and the data; the service files are the person's own systemd user units.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Home {
    /// The person's home folder.
    pub home: PathBuf,
}

impl Home {
    pub fn from_env() -> anyhow::Result<Home> {
        let home = std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
        Ok(Home { home: PathBuf::from(home) })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn at(home: impl Into<PathBuf>) -> Home {
        Home { home: home.into() }
    }

    /// `~/.pioneer`
    pub fn root(&self) -> PathBuf {
        self.home.join(".pioneer")
    }
    /// `~/.pioneer/config`, the bootstrap file.
    pub fn config(&self) -> PathBuf {
        self.root().join("config")
    }
    /// `~/.pioneer/secrets`, `NAME=value`, owner-only.
    pub fn secrets(&self) -> PathBuf {
        self.root().join("secrets")
    }
    /// `~/.pioneer/bin`, the programs.
    pub fn bin(&self) -> PathBuf {
        self.root().join("bin")
    }
    /// `~/.pioneer/bin/<part>`, one folder per part's programs.
    pub fn part_bin(&self, folder: &str) -> PathBuf {
        self.bin().join(folder)
    }
    /// `~/.pioneer/release.toml`: the version list the programs on this machine came from.
    pub fn installed_list(&self) -> PathBuf {
        self.root().join("release.toml")
    }
    /// `~/.pioneer/previous/`: the programs and settings an update replaced, kept until the update is done.
    pub fn previous(&self) -> PathBuf {
        self.root().join("previous")
    }
    /// `~/.config/systemd/user`
    pub fn units(&self) -> PathBuf {
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() && Path::new(&x).is_absolute() && self.is_real_home() => {
                PathBuf::from(x).join("systemd/user")
            }
            _ => self.home.join(".config/systemd/user"),
        }
    }
    /// `~/.local/bin`
    pub fn local_bin(&self) -> PathBuf {
        self.home.join(".local/bin")
    }

    fn is_real_home(&self) -> bool {
        std::env::var_os("HOME").map(PathBuf::from).as_deref() == Some(self.home.as_path())
    }

    /// A path from the bootstrap file: a leading `~/` is the person's home folder.
    pub fn expand(&self, p: &str) -> PathBuf {
        if p == "~" {
            self.home.clone()
        } else if let Some(rest) = p.strip_prefix("~/") {
            self.home.join(rest)
        } else {
            PathBuf::from(p)
        }
    }
}
