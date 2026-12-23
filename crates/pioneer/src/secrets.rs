//! The secrets file, `~/.pioneer/secrets` (stage 1, section 2): one `NAME=value` per line, no quotes, no
//! spaces around `=`, `#` lines are comments — the form systemd's `EnvironmentFile` reads. Owner-only.
//! A value is never shown, logged or written anywhere else; the menu reports a name as set or not set.

use crate::config::write_private;
use crate::paths::Home;
use anyhow::{Context, bail};

/// One line of the file, kept in order so comments and unknown lines survive a rewrite.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Pair(String, String),
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Secrets {
    lines: Vec<Line>,
}

/// Upper case letters, digits and `_`, starting with a letter.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A model service's key: `MODEL_KEY_` then upper case letters, digits and
/// `_`. The services refuse any other name, so a setting can never aim another secret at a model service.
pub fn model_key_name(name: &str) -> bool {
    name.strip_prefix("MODEL_KEY_").is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

/// The storage identities in SeaweedFS, one per consumer: the name in SeaweedFS's
/// identity file and the two secrets that hold its keys.
pub const STORAGE_IDENTITIES: [(&str, &str, &str); 3] = [
    ("datalake", "S3_DATALAKE_ACCESS_KEY", "S3_DATALAKE_SECRET_KEY"),
    ("worker", "S3_WORKER_ACCESS_KEY", "S3_WORKER_SECRET_KEY"),
    ("memory-builder", "S3_MEMORY_BUILDER_ACCESS_KEY", "S3_MEMORY_BUILDER_SECRET_KEY"),
];

/// Milestone 1's one shared pair, replaced by the identities above.
pub const OLD_SHARED: [&str; 2] = ["S3_ACCESS_KEY", "S3_SECRET_KEY"];

/// Names starting `PIONEER_` or `S3_` are ours and never chosen by the person.
pub fn ours(name: &str) -> bool {
    name.starts_with("PIONEER_") || name.starts_with("S3_")
}

impl Secrets {
    pub fn parse(text: &str) -> Secrets {
        let lines = text
            .lines()
            .map(|l| {
                let t = l.trim_start();
                if t.starts_with('#') || t.is_empty() {
                    return Line::Other(l.to_string());
                }
                match l.split_once('=') {
                    Some((n, v)) if valid_name(n) => Line::Pair(n.to_string(), v.to_string()),
                    _ => Line::Other(l.to_string()),
                }
            })
            .collect();
        Secrets { lines }
    }

    pub fn load(home: &Home) -> anyhow::Result<Secrets> {
        match std::fs::read_to_string(home.secrets()) {
            Ok(t) => Ok(Secrets::parse(&t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Secrets::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", home.secrets().display())),
        }
    }

    pub fn save(&self, home: &Home) -> anyhow::Result<()> {
        write_private(&home.secrets(), self.render().as_bytes())
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            match l {
                Line::Pair(n, v) => {
                    out.push_str(n);
                    out.push('=');
                    out.push_str(v);
                }
                Line::Other(t) => out.push_str(t),
            }
            out.push('\n');
        }
        out
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.lines.iter().rev().find_map(|l| match l {
            Line::Pair(n, v) if n == name => Some(v.as_str()),
            _ => None,
        })
    }

    /// Set or not set: true when the name has a non-empty value.
    pub fn is_set(&self, name: &str) -> bool {
        self.get(name).is_some_and(|v| !v.is_empty())
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for l in &self.lines {
            if let Line::Pair(n, _) = l {
                if !names.contains(n) {
                    names.push(n.clone());
                }
            }
        }
        names
    }

    /// Sets a value. A value cannot hold a line break (one line per name), and is kept exactly as typed.
    pub fn set(&mut self, name: &str, value: &str) -> anyhow::Result<()> {
        if !valid_name(name) {
            bail!("{name} is not a key name: upper case letters, digits and _, starting with a letter");
        }
        if value.contains('\n') || value.contains('\r') {
            bail!("a value is one line");
        }
        let mut done = false;
        self.lines.retain_mut(|l| match l {
            Line::Pair(n, v) if n == name => {
                if done {
                    false
                } else {
                    *v = value.to_string();
                    done = true;
                    true
                }
            }
            _ => true,
        });
        if !done {
            self.lines.push(Line::Pair(name.to_string(), value.to_string()));
        }
        Ok(())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn remove(&mut self, name: &str) {
        self.lines.retain(|l| !matches!(l, Line::Pair(n, _) if n == name));
    }
}

/// A random value for a key the install makes (SeaweedFS's keys), from the system's random source.
pub fn random_token(bytes: usize) -> anyhow::Result<String> {
    use std::io::Read;
    let mut buf = vec![0u8; bytes];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(hex::encode(buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn names_follow_the_rule() {
        assert!(valid_name("MODEL_KEY_NARRATOR"));
        assert!(valid_name("A1"));
        assert!(!valid_name("1A"));
        assert!(!valid_name("model_key"));
        assert!(!valid_name("_A"));
        assert!(!valid_name(""));
        assert!(!valid_name("A-B"));
        assert!(ours("S3_ACCESS_KEY") && ours("PIONEER_SERVICE_KEY") && !ours("MODEL_KEY_NARRATOR"));
        assert!(model_key_name("MODEL_KEY_NARRATOR") && model_key_name("MODEL_KEY_A_2"));
        assert!(!model_key_name("MODEL_KEY_") && !model_key_name("OPENAI_API_KEY") && !model_key_name("MODEL_KEY_a"));
        assert!(STORAGE_IDENTITIES.iter().all(|(_, a, s)| ours(a) && ours(s)));
    }

    #[test]
    fn keeps_comments_and_order_and_replaces_in_place() {
        let mut s = Secrets::parse("# made by the install\nS3_ACCESS_KEY=abc\nMODELS=one\n");
        s.set("MODELS", "two=with=equals").unwrap();
        s.set("NEW_KEY", "x").unwrap();
        assert_eq!(
            s.render(),
            "# made by the install\nS3_ACCESS_KEY=abc\nMODELS=two=with=equals\nNEW_KEY=x\n"
        );
        assert_eq!(s.get("MODELS"), Some("two=with=equals"));
        assert!(s.is_set("NEW_KEY"));
        assert!(!s.is_set("MISSING"));
        assert_eq!(s.names(), vec!["S3_ACCESS_KEY", "MODELS", "NEW_KEY"]);
        s.remove("NEW_KEY");
        assert!(!s.render().contains("NEW_KEY"));
    }

    #[test]
    fn refuses_bad_names_and_multiline_values() {
        let mut s = Secrets::default();
        assert!(s.set("lower", "x").is_err());
        assert!(s.set("GOOD", "a\nb").is_err());
        assert!(s.render().is_empty());
    }

    #[test]
    fn empty_value_is_not_set() {
        let s = Secrets::parse("MODELS=\n");
        assert!(!s.is_set("MODELS"));
        assert_eq!(s.names(), vec!["MODELS"]);
    }

    #[test]
    fn saves_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let mut s = Secrets::load(&home).unwrap();
        s.set("S3_ACCESS_KEY", &random_token(16).unwrap()).unwrap();
        s.save(&home).unwrap();
        let mode = std::fs::metadata(home.secrets()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let back = Secrets::load(&home).unwrap();
        assert_eq!(back.get("S3_ACCESS_KEY").unwrap().len(), 32);
    }

    #[test]
    fn random_tokens_differ() {
        assert_ne!(random_token(16).unwrap(), random_token(16).unwrap());
    }

    #[test]
    fn the_shipped_example_names_only_keys_the_services_take() {
        for line in include_str!("../../../examples/secrets.example").lines() {
            let Some((name, _)) = line.trim_start_matches("# ").split_once('=') else { continue };
            if name.contains(' ') {
                continue;
            }
            let storage = STORAGE_IDENTITIES.iter().any(|(_, a, b)| *a == name || *b == name);
            assert!(storage || model_key_name(name), "{name}");
        }
    }
}
