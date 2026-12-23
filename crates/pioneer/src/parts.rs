//! The three parts (the owner's three groups) and what each brings onto a machine.

use crate::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Gateway,
    Datalake,
    MemoryBuilder,
}

pub const ALL: [Part; 3] = [Part::Gateway, Part::Datalake, Part::MemoryBuilder];

impl Part {
    /// What the menu calls it: Editor, Memory store, Memory builder.
    pub fn label(self) -> &'static str {
        match self {
            Part::Gateway => "Editor",
            Part::Datalake => "Memory store",
            Part::MemoryBuilder => "Memory builder",
        }
    }
    /// The menu's name inside a sentence.
    pub fn name(self) -> String {
        format!("the {}", self.label())
    }
    /// The menu's name at the start of a sentence.
    pub fn title(self) -> String {
        format!("The {}", self.label())
    }
    /// Its service name, as systemd and the logs know it; the menu shows it only under Settings › Services.
    pub fn service_name(self) -> &'static str {
        match self {
            Part::Gateway => "the Gateway Service",
            Part::Datalake => "the Datalake Service",
            Part::MemoryBuilder => "the Memory Builder Service",
        }
    }
    /// Its table in the bootstrap file and its piece in the version list.
    pub fn key(self) -> &'static str {
        match self {
            Part::Gateway => "gateway",
            Part::Datalake => "datalake",
            Part::MemoryBuilder => "memory_builder",
        }
    }
    /// Its folder under `<data>/` (stage 1: `gateway/`, `datalake/`, `memory-builder/`).
    pub fn data_folder(self) -> &'static str {
        match self {
            Part::Gateway => "gateway",
            Part::Datalake => "datalake",
            Part::MemoryBuilder => "memory-builder",
        }
    }
    /// What the install screen says it is.
    pub fn blurb(self) -> &'static str {
        match self {
            Part::Gateway => "your browser workspace for AI agents",
            Part::Datalake => "saves your chats and searchable memory",
            Part::MemoryBuilder => "summarizes and indexes saved chats",
        }
    }
    pub fn from_key(k: &str) -> Option<Part> {
        match k {
            "gateway" => Some(Part::Gateway),
            "datalake" => Some(Part::Datalake),
            "memory_builder" | "memory-builder" => Some(Part::MemoryBuilder),
            _ => None,
        }
    }
    /// The pieces of the version list this part installs.
    pub fn pieces(self) -> &'static [&'static str] {
        match self {
            // Node, for the ACP adapters the Gateway Service starts with npx; the memory
            // client, dt, through which the Gateway Service sends conversations to the Datalake Service.
            Part::Gateway => &["gateway", "node", "memory_client"],
            // Pioneer Model Manager comes with the store, so turning on local models later downloads only the models.
            Part::Datalake => &["datalake", "seaweedfs", "seaweedfs_worker", "modelmanager"],
            Part::MemoryBuilder => &["memory_builder"],
        }
    }
    /// Its main service file.
    pub fn unit(self) -> &'static str {
        match self {
            Part::Gateway => "pioneer-gateway.service",
            Part::Datalake => "pioneer-datalake.service",
            Part::MemoryBuilder => "pioneer-memory-builder.service",
        }
    }
    /// Every service file it brings, in start order.
    pub fn units(self) -> &'static [&'static str] {
        match self {
            Part::Gateway => &["pioneer-gateway.service"],
            Part::Datalake => &[
                "pioneer-seaweedfs.service",
                "pioneer-seaweedfs-admin.service",
                "pioneer-seaweedfs-worker.service",
                "pioneer-datalake.service",
            ],
            Part::MemoryBuilder => &["pioneer-memory-builder.service"],
        }
    }
    /// The call that says it is up: the settings list, or the Memory Builder Service's health (its only call).
    pub fn ready_path(self) -> &'static str {
        match self {
            Part::MemoryBuilder => "/health",
            _ => "/settings",
        }
    }
    /// It needs a Datalake Service to work.
    pub fn needs_datalake(self) -> bool {
        matches!(self, Part::MemoryBuilder | Part::Gateway)
    }
    /// It cannot run at all without one (the Gateway Service runs without one).
    pub fn requires_datalake(self) -> bool {
        matches!(self, Part::MemoryBuilder)
    }

    pub fn here(self, c: &Config) -> bool {
        match self {
            Part::Gateway => c.gateway.here,
            Part::Datalake => c.datalake.here,
            Part::MemoryBuilder => c.memory_builder.here,
        }
    }
    pub fn set_here(self, c: &mut Config, v: bool) {
        match self {
            Part::Gateway => c.gateway.here = v,
            Part::Datalake => c.datalake.here = v,
            Part::MemoryBuilder => c.memory_builder.here = v,
        }
    }
    pub fn port(self, c: &Config) -> u16 {
        match self {
            Part::Gateway => c.gateway.port,
            Part::Datalake => c.datalake.port,
            Part::MemoryBuilder => c.memory_builder.port,
        }
    }
    pub fn set_port(self, c: &mut Config, p: u16) {
        match self {
            Part::Gateway => c.gateway.port = p,
            Part::Datalake => c.datalake.port = p,
            Part::MemoryBuilder => c.memory_builder.port = p,
        }
    }
    pub fn reachable(self, c: &Config) -> bool {
        match self {
            Part::Gateway => c.gateway.reachable,
            Part::Datalake => c.datalake.reachable,
            Part::MemoryBuilder => c.memory_builder.reachable,
        }
    }
    pub fn set_reachable(self, c: &mut Config, v: bool) {
        match self {
            Part::Gateway => c.gateway.reachable = v,
            Part::Datalake => c.datalake.reachable = v,
            Part::MemoryBuilder => c.memory_builder.reachable = v,
        }
    }
    pub fn address(self, c: &Config) -> &str {
        match self {
            Part::Gateway => &c.gateway.address,
            Part::Datalake => &c.datalake.address,
            Part::MemoryBuilder => &c.memory_builder.address,
        }
    }
    pub fn set_address(self, c: &mut Config, a: String) {
        match self {
            Part::Gateway => c.gateway.address = a,
            Part::Datalake => c.datalake.address = a,
            Part::MemoryBuilder => c.memory_builder.address = a,
        }
    }
    /// Where the menu reaches it: this machine's port, or the address it was given.
    pub fn base_url(self, c: &Config) -> Option<String> {
        if self.here(c) {
            Some(format!("http://127.0.0.1:{}", self.port(c)))
        } else if !self.address(c).is_empty() {
            Some(self.address(c).trim_end_matches('/').to_string())
        } else {
            None
        }
    }
    /// The address shown on screens: `127.0.0.1:8701`, or `<this machine's name>:8701` once reachable,
    /// or the other machine's `host:port`.
    pub fn shown_address(self, c: &Config) -> String {
        if self.here(c) {
            let host = if self.reachable(c) { hostname() } else { "127.0.0.1".to_string() };
            format!("{host}:{}", self.port(c))
        } else {
            let a = self.address(c);
            a.trim_start_matches("http://")
                .trim_start_matches("https://")
                .trim_end_matches('/')
                .to_string()
        }
    }
}

/// This machine's name, as the other machines on its network know it.
pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this-machine".into())
}

/// `machine-a:8701` → `http://machine-a:8701`; an address the person typed, made into one the menu calls.
pub fn normalize_address(typed: &str, default_port: u16) -> String {
    let t = typed.trim().trim_end_matches('/');
    if t.is_empty() {
        return String::new();
    }
    let with_scheme = if t.starts_with("http://") || t.starts_with("https://") {
        t.to_string()
    } else {
        format!("http://{t}")
    };
    let after = with_scheme.split_once("://").map(|x| x.1).unwrap_or("");
    let host_part = after.split('/').next().unwrap_or("");
    let has_port = host_part
        .rsplit_once(':')
        .is_some_and(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    if has_port { with_scheme } else { format!("{with_scheme}:{default_port}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(normalize_address("machine-a:8701", 8701), "http://machine-a:8701");
        assert_eq!(normalize_address("machine-a", 8701), "http://machine-a:8701");
        assert_eq!(normalize_address("http://10.0.0.2:9/", 8701), "http://10.0.0.2:9");
        assert_eq!(normalize_address("  ", 8701), "");
    }

    #[test]
    fn names() {
        assert_eq!(Part::Datalake.title(), "The Memory store");
        assert_eq!(Part::Gateway.name(), "the Editor");
        assert_eq!(Part::MemoryBuilder.service_name(), "the Memory Builder Service");
        assert_eq!(Part::from_key("memory-builder"), Some(Part::MemoryBuilder));
    }

    #[test]
    fn where_the_menu_reaches_a_part() {
        let mut c = Config::default();
        assert_eq!(Part::Datalake.base_url(&c), None);
        c.datalake.address = "http://box:8701/".into();
        assert_eq!(Part::Datalake.base_url(&c).unwrap(), "http://box:8701");
        assert_eq!(Part::Datalake.shown_address(&c), "box:8701");
        c.datalake.here = true;
        assert_eq!(Part::Datalake.base_url(&c).unwrap(), "http://127.0.0.1:8701");
        c.datalake.reachable = true;
        assert_eq!(Part::Datalake.shown_address(&c), format!("{}:8701", hostname()));
    }
}
