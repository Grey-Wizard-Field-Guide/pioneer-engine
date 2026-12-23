//! The menu's screens. Every action comes
//! back to the main menu; Quit leaves.

use super::view::*;
use crate::actions::{self, InstallRequest, PortOf, Report};
use crate::client::{self, Answer};
use crate::config::{Config, Dictation};
use crate::dictation;
use crate::localmodels::{self, State as LocalState};
use crate::parts::{ALL, Part, normalize_address};
use crate::paths::Home;
use crate::secrets::{self, Secrets};
use crate::system;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::{Line, Span};
use serde_json::{Value, json};
use std::time::Duration;

/// Work that needs the whole terminal (downloads with progress, Linux asking for a password).
pub enum Job {
    Install { req: InstallRequest, title: String, flow: InstallFlow },
    Update { title: String },
    Linger(bool),
    /// Local models: download the accepted plan and turn them on; turn them back on; off; delete.
    LocalOn { accept: String },
    LocalBackOn,
    LocalCpu,
    LocalOff,
    LocalDelete,
    /// Dictation: download the accepted speech plan (when anything is missing) and turn dictation on with it.
    DictationLocal { accept: String },
}

#[derive(Clone, Debug)]
pub struct InstallFlow {
    pub parts: Vec<Part>,
    pub title: String,
    pub address: Option<String>,
    pub linger: Option<bool>,
}

/// One service in Settings › Model services: a slot (Summarizer, Embedder) or one task under Advanced.
#[derive(Clone, Debug)]
pub struct ModelRow {
    pub label: String,
    /// Its settings, `models.<task_type>`: a slot writes the same value to each.
    pub keys: Vec<String>,
    pub owner: Part,
    /// The first key's value, when it has one.
    pub value: Option<Value>,
    /// The person set it (not the release's default).
    pub set: bool,
    /// A slot's tasks hold different values (set one by one under Advanced).
    pub custom: bool,
    pub state: String,
    /// The key named in its value that has no value on this machine.
    pub missing_key: Option<String>,
    pub base: Option<String>,
    pub rev: i64,
    /// The Datalake Service's machine, when it is not this one: its settings are changed only there (it
    /// answers 403 `settings_local_only` elsewhere), so here the row is shown and not changed.
    pub elsewhere: Option<String>,
    /// Under Advanced: what it uses, in words.
    pub uses: String,
}

impl ModelRow {
    /// The Gateway Service keeps it to the Editor (403 `editor_only`): the menu shows it and does not offer to change it.
    pub fn editor_only(&self) -> bool {
        self.keys.iter().any(|k| k == "models.dictation" || k.starts_with("harness.agents."))
    }
    fn is_slot(&self) -> bool {
        self.label == "Summarizer" || self.label == "Embedder"
    }
    fn is_embedder(&self) -> bool {
        self.keys.len() == 1 && self.keys[0] == "models.embedder"
    }
    fn field(&self, f: &str) -> String {
        self.value.as_ref().and_then(|v| v[f].as_str()).unwrap_or("").to_string()
    }
    /// Its saved service, when one is set.
    fn place(&self) -> Option<Place> {
        let url = self.field("url");
        (!url.is_empty() && self.value.as_ref().is_some_and(|v| v["kind"] != "nothing")).then(|| place_of(&url, &self.field("model")))
    }
}

/// What saving asks first.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// A billed service: the lines say where the chats go.
    Billed(Vec<String>),
    /// The embedder's model changes: search is rebuilt.
    Rebuild,
    /// A speech service off this machine and network: the lines say where the speech goes.
    Speech(Vec<String>),
}

/// What Settings › Model services › Dictation knows, read once when the screen opens.
#[derive(Clone, Debug, PartialEq)]
pub struct DictationView {
    /// The Gateway Service, which runs the Editor and its dictation, is on this machine.
    pub here: bool,
    /// The person chose dictation in the Editor: its choice wins over the menu's.
    pub in_editor: bool,
    /// `[dictation]` in `~/.pioneer/config`.
    pub now: Option<Dictation>,
    /// Pioneer Model Manager is here (it comes with the Memory store), so Parakeet can run here.
    pub local: bool,
    /// The speech model's files are on this machine.
    pub on_disk: bool,
    /// The speech service's key name that has no value on this machine.
    pub missing_key: Option<String>,
    /// The Gateway Service's port: the Editor's address on this machine.
    pub port: u16,
}

/// The choices on the Dictation screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DictationChoice {
    Local,
    Service,
    Off,
    OffAndDelete,
    Back,
}

pub enum Screen {
    Main { sel: usize },
    Install { sel: usize },
    AskAddress { flow: InstallFlow, input: String, failed: Option<String>, sel: usize },
    Logout { flow: InstallFlow, yes: bool },
    Result { crumbs: Vec<String>, report: Report, retry: Option<InstallFlow>, sel: usize },
    Settings { sel: usize },
    Services { sel: usize },
    Service { part: Part, sel: usize, msg: Option<(bool, String)> },
    Reachable { part: Part, sel: usize },
    Elsewhere { part: Part, sel: usize, input: Option<String>, msg: Option<(bool, String)> },
    Models { sel: usize, rows: Vec<ModelRow>, note: Vec<String>, status: String, local: Option<LocalState>, dictation: DictationView },
    /// What turning on local models downloads, its licences, and the choice to accept them.
    LocalSetup { sel: usize, plan: Result<localmodels::Plan, String>, replaces: Vec<String> },
    /// The licence texts: the local models' (`speech` false) or the speech model's.
    LocalLicences { lines: Vec<String>, top: usize, speech: bool },
    LocalManage { sel: usize, state: LocalState, size: u64, why: Option<String> },
    Advanced { sel: usize, rows: Vec<ModelRow>, note: Vec<String> },
    /// Where the Editor's speech goes: Parakeet here, the person's own service, or off. `busy`: turning off
    /// waits to run (with the files deleted when true), after the screen shows the wait.
    Dictation { sel: usize, view: DictationView, msg: Option<(bool, String)>, busy: Option<bool> },
    /// What turning on Parakeet downloads, its license, and the choice to accept it.
    DictationSetup { sel: usize, plan: Result<dictation::Plan, String> },
    /// The person's own speech service: its address, model and key name.
    DictationService {
        url: String,
        model: String,
        key: String,
        focus: usize,
        msg: Option<(bool, String)>,
        /// The person said yes to sending their speech off this machine and network, for what is typed now.
        ok_leaves: bool,
        checking: bool,
    },
    ModelEdit {
        row: ModelRow,
        url: String,
        model: String,
        key: String,
        focus: usize,
        msg: Option<(bool, String)>,
        /// The person said yes to a billed service, or to rebuilding search, for what is typed now.
        ok_billed: bool,
        ok_rebuild: bool,
        /// Saving: the screen shows the wait, then the save runs (the embedder's check takes up to 12 s).
        checking: bool,
    },
    ModelConfirm { label: String, ask: Ask, sel: usize },
    Keys { sel: usize, rows: Vec<(String, bool)>, msg: Option<(bool, String)> },
    KeyName { input: String, err: Option<String> },
    KeyValue { name: String, input: String },
    Ports { sel: usize, input: Option<String>, msg: Option<(bool, String)> },
    Colours { sel: usize, current: Result<String, String>, msg: Option<(bool, String)> },
    Update { sel: usize, latest: Result<String, String> },
    Remove { sel: usize },
    RemoveOne { part: Part, sel: usize, done: Option<Report> },
    RemoveAll { sel: usize, delete_data: Option<bool>, done: Option<Report> },
}

pub struct App {
    pub home: Home,
    pub stack: Vec<Screen>,
    pub quit: bool,
    pub job: Option<Job>,
    /// After a Remove, the menu leaves once nothing is left on this machine.
    pub exit_when_empty: bool,
}

const MAIN: [(&str, &str); 6] = [
    ("Install", "Editor, Memory store, Memory builder, or all three"),
    ("Settings", "ports, model services, keys, colours"),
    ("Update", "to the latest release"),
    ("Remove", "one part, or everything"),
    ("Open the Editor", "in your browser"),
    ("Quit", ""),
];

const SETTINGS: [(&str, &str); 6] = [
    ("Services", "see and manage each service"),
    ("Model services", "which service each memory task uses"),
    ("Keys", "names; values stay in ~/.pioneer/secrets"),
    ("Ports", ""),
    ("Colours", ""),
    ("Back", ""),
];

const COLOURS: [(&str, &str); 2] = [("tokyo-night", "Tokyo Night"), ("noctis", "Noctis")];

fn config(home: &Home) -> Config {
    Config::load(home).unwrap_or_default()
}

fn here_names(c: &Config) -> String {
    ALL.iter().filter(|p| p.here(c)).map(|p| p.name()).collect::<Vec<_>>().join(", ")
}

fn msg_line(msg: &Option<(bool, String)>) -> Vec<Line<'static>> {
    match msg {
        Some((true, m)) => vec![blank(), Line::from(vec![b("  ✓ ", GREEN), s(m.clone(), FG)])],
        Some((false, m)) => vec![blank(), Line::from(vec![b("  ✗ ", RED), s(m.clone(), FG)])],
        None => vec![],
    }
}

fn up(sel: &mut usize, n: usize) {
    *sel = if *sel == 0 { n - 1 } else { *sel - 1 };
}
fn down(sel: &mut usize, n: usize) {
    *sel = (*sel + 1) % n;
}

/// Text typed into a box.
fn edit(input: &mut String, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.push(c);
            true
        }
        KeyCode::Backspace => {
            input.pop();
            true
        }
        _ => false,
    }
}

impl App {
    pub fn new(home: Home) -> App {
        App { home, stack: vec![Screen::Main { sel: 0 }], quit: false, job: None, exit_when_empty: false }
    }

    fn release(&self) -> String {
        actions::installed_list(&self.home).map(|(l, _)| l.release).unwrap_or_else(|_| "0.1.0".into())
    }

    pub fn to_main(&mut self) {
        self.stack.truncate(1);
        if config(&self.home).nothing_here() && self.exit_when_empty {
            self.quit = true;
        }
    }

    // ---------------------------------------------------------------- install flow

    pub fn start_install(&mut self, parts: Vec<Part>, title: String) {
        let flow = InstallFlow { parts, title, address: None, linger: None };
        self.next_install(flow);
    }

    fn next_install(&mut self, flow: InstallFlow) {
        let c = config(&self.home);
        let datalake_after = c.datalake.here || flow.parts.contains(&Part::Datalake);
        if flow.address.is_none() && !datalake_after && flow.parts.iter().any(|p| p.needs_datalake()) {
            let input = c.datalake.address.trim_start_matches("http://").to_string();
            self.stack.push(Screen::AskAddress { flow, input, failed: None, sel: 0 });
            return;
        }
        if flow.linger.is_none() && !system::lingering() {
            self.stack.push(Screen::Logout { flow, yes: true });
            return;
        }
        let req = InstallRequest {
            parts: flow.parts.clone(),
            datalake_address: flow.address.clone().unwrap_or_default(),
            linger: flow.linger.unwrap_or(true),
        };
        let title = flow.title.clone();
        self.job = Some(Job::Install { req, title, flow });
    }

    pub fn show_result(&mut self, crumbs: Vec<String>, report: Report, retry: Option<InstallFlow>) {
        self.stack.truncate(1);
        self.stack.push(Screen::Result { crumbs, report, retry, sel: 0 });
    }

    /// A model service's save waits to run: the screen has shown the wait, so the save runs now.
    pub fn check_waiting(&self) -> bool {
        matches!(
            self.stack.last(),
            Some(Screen::ModelEdit { checking: true, .. } | Screen::DictationService { checking: true, .. } | Screen::Dictation { busy: Some(_), .. })
        )
    }

    pub fn run_check(&mut self) {
        let home = self.home.clone();
        match self.stack.last_mut() {
            Some(Screen::ModelEdit { row, url, model, key, msg, ok_billed, ok_rebuild, checking, .. }) => {
                *msg = Some(save_model(&home, row, url, model, key));
                (*ok_billed, *ok_rebuild, *checking) = (false, false, false);
            }
            Some(Screen::DictationService { url, model, key, msg, ok_leaves, checking, .. }) => {
                *msg = Some(save_dictation_service(&home, url, model, key));
                (*ok_leaves, *checking) = (false, false);
            }
            Some(Screen::Dictation { sel, view, msg, busy: busy @ Some(_) }) => {
                let delete = busy.take().unwrap_or(false);
                *msg = Some(report_words(dictation::turn_off(&home, delete), "Dictation is off; the Editor restarted and is ready."));
                *view = dictation_view(&home);
                *sel = 0;
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- keys

    pub fn key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        let home = self.home.clone();
        let Some(top) = self.stack.pop() else { return };
        let mut push_back = true;
        let mut then: Vec<Screen> = Vec::new();
        let mut top = top;
        let code = key.code;
        let esc = code == KeyCode::Esc;
        match &mut top {
            Screen::Main { sel } => match code {
                KeyCode::Up => up(sel, 6),
                KeyCode::Down => down(sel, 6),
                KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
                KeyCode::Enter => match *sel {
                    0 => then.push(Screen::Install { sel: 0 }),
                    1 => then.push(Screen::Settings { sel: 0 }),
                    2 => then.push(Screen::Update { sel: 0, latest: latest_release(&home) }),
                    3 => then.push(Screen::Remove { sel: 0 }),
                    4 => {
                        let report = Report { notes: actions::open_editor(&home, Duration::ZERO), ..Default::default() };
                        then.push(Screen::Result { crumbs: vec!["Open the Editor".into()], report, retry: None, sel: 0 });
                    }
                    _ => self.quit = true,
                },
                _ => {}
            },
            Screen::Install { sel } => match code {
                KeyCode::Up => up(sel, 5),
                KeyCode::Down => down(sel, 5),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    let choice = match *sel {
                        0 => Some((ALL.to_vec(), "All three on this machine".to_string())),
                        1 => Some((vec![Part::Gateway], Part::Gateway.label().to_string())),
                        2 => Some((vec![Part::Datalake], Part::Datalake.label().to_string())),
                        3 => Some((vec![Part::MemoryBuilder], Part::MemoryBuilder.label().to_string())),
                        _ => None,
                    };
                    match choice {
                        Some((parts, title)) => {
                            self.stack.push(top);
                            self.start_install(parts, title);
                            return;
                        }
                        None => push_back = false,
                    }
                }
                _ => {}
            },
            Screen::AskAddress { flow, input, failed, sel } => {
                if failed.is_some() {
                    match code {
                        KeyCode::Up => up(sel, 3),
                        KeyCode::Down => down(sel, 3),
                        KeyCode::Esc => {
                            *failed = None;
                        }
                        KeyCode::Enter => match *sel {
                            0 => {
                                let addr = normalize_address(input, config(&home).datalake.port);
                                if client::reaches(&addr) {
                                    let mut f = flow.clone();
                                    f.address = Some(addr);
                                    self.stack.push(top);
                                    self.next_install(f);
                                    return;
                                }
                            }
                            1 => {
                                *failed = None;
                                input.clear();
                            }
                            _ => {
                                self.to_main();
                                return;
                            }
                        },
                        _ => {}
                    }
                } else if esc {
                    push_back = false;
                } else if code == KeyCode::Enter {
                    let addr = normalize_address(input, config(&home).datalake.port);
                    if addr.is_empty() {
                        if !flow.parts.iter().any(|p| p.requires_datalake()) {
                            let mut f = flow.clone();
                            f.address = Some(String::new());
                            self.stack.push(top);
                            self.next_install(f);
                            return;
                        }
                    } else if client::reaches(&addr) {
                        let mut f = flow.clone();
                        f.address = Some(addr);
                        self.stack.push(top);
                        self.next_install(f);
                        return;
                    } else {
                        *failed = Some(addr);
                        *sel = 0;
                    }
                } else {
                    edit(input, key);
                }
            }
            Screen::Logout { flow, yes } => match code {
                KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Tab => *yes = !*yes,
                KeyCode::Char('y') => *yes = true,
                KeyCode::Char('n') => *yes = false,
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    let mut f = flow.clone();
                    f.linger = Some(*yes);
                    self.stack.push(top);
                    self.next_install(f);
                    return;
                }
                _ => {}
            },
            Screen::Result { report, retry, sel, .. } => {
                if report.failed.is_some() {
                    let n = if retry.is_some() { 2 } else { 1 };
                    match code {
                        KeyCode::Up => up(sel, n),
                        KeyCode::Down => down(sel, n),
                        KeyCode::Esc => {
                            self.to_main();
                            return;
                        }
                        KeyCode::Enter => {
                            if *sel == 0 && retry.is_some() {
                                let mut f = retry.clone().unwrap();
                                f.address = None;
                                self.stack.truncate(1);
                                self.next_install(f);
                                return;
                            }
                            self.to_main();
                            return;
                        }
                        _ => {}
                    }
                } else if matches!(code, KeyCode::Enter | KeyCode::Esc) {
                    self.to_main();
                    return;
                }
            }
            Screen::Settings { sel } => match code {
                KeyCode::Up => up(sel, 6),
                KeyCode::Down => down(sel, 6),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => match *sel {
                    0 => then.push(Screen::Services { sel: 0 }),
                    1 => then.push(models_screen(&home)),
                    2 => then.push(keys_screen(&home, None)),
                    3 => then.push(Screen::Ports { sel: 0, input: None, msg: None }),
                    4 => then.push(colours_screen(&home)),
                    _ => push_back = false,
                },
                _ => {}
            },
            Screen::Services { sel } => match code {
                KeyCode::Up => up(sel, 4),
                KeyCode::Down => down(sel, 4),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    if *sel == 3 {
                        push_back = false;
                    } else {
                        let part = ALL[*sel];
                        if part.here(&config(&home)) {
                            then.push(Screen::Service { part, sel: 0, msg: None });
                        } else {
                            then.push(Screen::Elsewhere { part, sel: 0, input: None, msg: None });
                        }
                    }
                }
                _ => {}
            },
            Screen::Service { part, sel, msg } => {
                let part = *part;
                let running = system::unit_state(part.unit()).running();
                let rows = service_rows(running);
                match code {
                    KeyCode::Up => up(sel, rows.len()),
                    KeyCode::Down => down(sel, rows.len()),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter => match rows[*sel] {
                        "Restart" | "Start" | "Stop" => {
                            let verb = rows[*sel].to_lowercase();
                            *msg = Some(match actions::service_action(part, &verb) {
                                Ok(()) => (true, format!("{} {}", past(&verb), part.service_name())),
                                Err(e) => (false, e.to_string()),
                            });
                            *sel = 0;
                        }
                        "Starts on its own after logout" => {
                            self.job = Some(Job::Linger(!system::lingering()));
                        }
                        "Reachable from your other machines" => {
                            if part.reachable(&config(&home)) {
                                *msg = Some(match actions::set_reachable(&home, part, false) {
                                    Ok(r) if r.all_ok() => (true, "Back to this machine only.".into()),
                                    Ok(r) => (false, r.steps.last().map(|s| s.detail.clone()).unwrap_or_default()),
                                    Err(e) => (false, e.to_string()),
                                });
                            } else {
                                then.push(Screen::Reachable { part, sel: 1 });
                            }
                        }
                        _ => push_back = false,
                    },
                    _ => {}
                }
            }
            Screen::Reachable { part, sel } => match code {
                KeyCode::Up => up(sel, 2),
                KeyCode::Down => down(sel, 2),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    let part = *part;
                    push_back = false;
                    if *sel == 0 {
                        let m = match actions::set_reachable(&home, part, true) {
                            Ok(r) if r.all_ok() => (
                                true,
                                format!("Reachable from your other machines at {}.", part.shown_address(&config(&home))),
                            ),
                            Ok(r) => (false, r.steps.last().map(|s| s.detail.clone()).unwrap_or_default()),
                            Err(e) => (false, e.to_string()),
                        };
                        if let Some(Screen::Service { msg, .. }) = self.stack.last_mut() {
                            *msg = Some(m);
                        }
                    }
                }
                _ => {}
            },
            Screen::Elsewhere { part, sel, input, msg } => {
                let part = *part;
                let c = config(&home);
                if let Some(text) = input {
                    match code {
                        KeyCode::Esc => *input = None,
                        KeyCode::Enter => {
                            let addr = normalize_address(text, part.port(&c));
                            let mut c = c.clone();
                            part.set_address(&mut c, addr.clone());
                            *msg = Some(match c.save(&home) {
                                Ok(()) if addr.is_empty() => (true, "No address: none is used.".into()),
                                Ok(()) if client::part_answers(part, &addr) => (true, format!("Saved. It answers at {}.", part.shown_address(&c))),
                                Ok(()) => (false, format!("Saved, but nothing answers at {} yet.", part.shown_address(&c))),
                                Err(e) => (false, e.to_string()),
                            });
                            *input = None;
                        }
                        _ => {
                            edit(text, key);
                        }
                    }
                } else {
                    match code {
                        KeyCode::Up => up(sel, 3),
                        KeyCode::Down => down(sel, 3),
                        KeyCode::Esc => push_back = false,
                        KeyCode::Enter => match *sel {
                            0 => *input = Some(part.shown_address(&c)),
                            1 => {
                                self.stack.push(top);
                                self.start_install(vec![part], part.label().to_string());
                                return;
                            }
                            _ => push_back = false,
                        },
                        _ => {}
                    }
                }
            }
            Screen::Models { sel, rows, note, local, dictation: view, .. } => {
                let off = local.is_some() as usize;
                let n = rows.len() + 3 + off;
                match code {
                    KeyCode::Up => up(sel, n),
                    KeyCode::Down => down(sel, n),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter if off == 1 && *sel == 0 => then.push(local_screen(&home, local.unwrap_or(LocalState::Off), rows)),
                    KeyCode::Enter if *sel == rows.len() + off && !view.here => {
                        let line = "Dictation: the Editor isn't installed here; set it where the Editor runs.".to_string();
                        note.retain(|n| *n != line);
                        note.insert(0, line);
                    }
                    KeyCode::Enter if *sel == rows.len() + off => then.push(dictation_screen(&home)),
                    KeyCode::Enter if *sel == rows.len() + off + 1 => then.push(advanced_screen(&home)),
                    KeyCode::Enter if *sel > rows.len() + off + 1 => push_back = false,
                    KeyCode::Enter => match open_row(&rows[*sel - off]) {
                        Ok(s) => then.push(s),
                        Err(line) => {
                            note.retain(|n| *n != line);
                            note.insert(0, line);
                        }
                    },
                    _ => {}
                }
            }
            Screen::LocalSetup { sel, plan, .. } => {
                let accept = plan.as_ref().ok().filter(|p| p.ready).map(|p| p.id.clone());
                match code {
                    // Read the licences (0), I accept (1, only when it can be accepted), No (2).
                    KeyCode::Up if accept.is_some() => up(sel, 3),
                    KeyCode::Down if accept.is_some() => down(sel, 3),
                    KeyCode::Up | KeyCode::Down => *sel = if *sel == 0 { 2 } else { 0 },
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter if *sel == 0 => then.push(licences_screen(&home)),
                    KeyCode::Enter if *sel == 1 && accept.is_some() => {
                        self.job = Some(Job::LocalOn { accept: accept.unwrap_or_default() });
                    }
                    KeyCode::Enter => push_back = false,
                    _ => {}
                }
            }
            Screen::LocalLicences { lines, top, .. } => match code {
                KeyCode::Up => *top = top.saturating_sub(1),
                KeyCode::Down => *top = (*top + 1).min(lines.len().saturating_sub(1)),
                KeyCode::PageUp => *top = top.saturating_sub(20),
                KeyCode::PageDown | KeyCode::Char(' ') => *top = (*top + 20).min(lines.len().saturating_sub(1)),
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => push_back = false,
                _ => {}
            },
            Screen::LocalManage { sel, state, .. } => match code {
                KeyCode::Up => up(sel, 3),
                KeyCode::Down => down(sel, 3),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => match *sel {
                    0 if *state == LocalState::Downloaded => self.job = Some(Job::LocalBackOn),
                    0 if *state == LocalState::NoGraphics => self.job = Some(Job::LocalCpu),
                    0 => self.job = Some(Job::LocalOff),
                    1 => self.job = Some(Job::LocalDelete),
                    _ => push_back = false,
                },
                _ => {}
            },
            Screen::Dictation { sel, view, msg, busy } => {
                let choices = dictation_choices(view);
                match code {
                    _ if busy.is_some() => {}
                    KeyCode::Up => up(sel, choices.len()),
                    KeyCode::Down => down(sel, choices.len()),
                    KeyCode::Esc => {
                        push_back = false;
                        refresh_models(&mut self.stack, &home);
                    }
                    KeyCode::Enter => match choices[*sel] {
                        DictationChoice::Local => {
                            *msg = None;
                            let plan = dictation::plan(&home).map_err(|e| format!("{e:#}"));
                            let sel = if plan.as_ref().is_ok_and(|p| p.ready) { 2 } else { 1 };
                            then.push(Screen::DictationSetup { sel, plan });
                        }
                        DictationChoice::Service => {
                            *msg = None;
                            then.push(dictation_service_screen(view));
                        }
                        DictationChoice::Off => *busy = Some(false),
                        DictationChoice::OffAndDelete => *busy = Some(true),
                        DictationChoice::Back => {
                            push_back = false;
                            refresh_models(&mut self.stack, &home);
                        }
                    },
                    _ => {}
                }
            }
            Screen::DictationSetup { sel, plan } => {
                // Read the license (0), I accept (1) and No, go back (2) when it can be accepted; else Back (1).
                let accept = plan.as_ref().ok().filter(|p| p.ready).map(|p| p.id.clone());
                let n = if accept.is_some() { 3 } else { 2 };
                match code {
                    KeyCode::Up => up(sel, n),
                    KeyCode::Down => down(sel, n),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter if *sel == 0 => then.push(speech_licence_screen(&home)),
                    KeyCode::Enter if *sel == 1 && accept.is_some() => {
                        self.job = Some(Job::DictationLocal { accept: accept.unwrap_or_default() });
                    }
                    KeyCode::Enter => push_back = false,
                    _ => {}
                }
            }
            Screen::DictationService { url, model, key: keyname, focus, msg, ok_leaves, checking } => {
                // Address (0), Model (1), Key name (2), Save (3), Back (4).
                match code {
                    _ if *checking => {}
                    KeyCode::Up | KeyCode::BackTab => up(focus, 5),
                    KeyCode::Down | KeyCode::Tab => down(focus, 5),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter if *focus < 3 => down(focus, 5),
                    KeyCode::Enter if *focus == 3 => match dictation_fields_ok(url, model, keyname) {
                        Err(why) => *msg = Some((false, why)),
                        Ok(()) => {
                            *msg = None;
                            match speech_leaves(&config(&home), url, model) {
                                Some(lines) if !*ok_leaves => {
                                    then.push(Screen::ModelConfirm { label: "Dictation".into(), ask: Ask::Speech(lines), sel: 1 })
                                }
                                _ => *checking = true,
                            }
                        }
                    },
                    KeyCode::Enter => push_back = false,
                    _ => {
                        let changed = match *focus {
                            0 => edit(url, key),
                            1 => edit(model, key),
                            2 => {
                                if let KeyCode::Char(c) = code {
                                    if !key.modifiers.contains(KeyModifiers::CONTROL) {
                                        keyname.push(c.to_ascii_uppercase());
                                    }
                                    true
                                } else {
                                    edit(keyname, key)
                                }
                            }
                            _ => false,
                        };
                        if changed {
                            *ok_leaves = false;
                        }
                    }
                }
            }
            Screen::Advanced { sel, rows, note } => {
                let n = rows.len() + 1;
                match code {
                    KeyCode::Up => up(sel, n),
                    KeyCode::Down => down(sel, n),
                    KeyCode::Esc => {
                        push_back = false;
                        refresh_models(&mut self.stack, &home);
                    }
                    KeyCode::Enter if *sel == rows.len() => {
                        push_back = false;
                        refresh_models(&mut self.stack, &home);
                    }
                    KeyCode::Enter => match open_row(&rows[*sel]) {
                        Ok(s) => then.push(s),
                        Err(line) => {
                            note.retain(|n| *n != line);
                            note.insert(0, line);
                        }
                    },
                    _ => {}
                }
            }
            Screen::ModelEdit { row, url, model, key: keyname, focus, msg, ok_billed, ok_rebuild, checking } => {
                let choices = edit_choices(row);
                let n = 3 + choices.len();
                match code {
                    _ if *checking => {}
                    KeyCode::Up | KeyCode::BackTab => up(focus, n),
                    KeyCode::Down | KeyCode::Tab => down(focus, n),
                    KeyCode::Esc => {
                        push_back = false;
                        refresh_models(&mut self.stack, &home);
                    }
                    KeyCode::Enter if *focus < 3 => down(focus, n),
                    KeyCode::Enter => match choices[*focus - 3] {
                        EditChoice::Save => match fields_ok(url, model, keyname) {
                            Err(why) => *msg = Some((false, why)),
                            Ok(()) => {
                                *msg = None;
                                if let Some(c) = next_save_step(row, url, model, *ok_billed, *ok_rebuild) {
                                    then.push(c);
                                } else {
                                    *checking = true;
                                }
                            }
                        },
                        EditChoice::Off => {
                            let m = reset_model(&home, row);
                            if m.0 {
                                (*url, *model, *keyname) = (row.field("url"), row.field("model"), row.field("key_env"));
                            }
                            *msg = Some(m);
                        }
                        EditChoice::Back => {
                            push_back = false;
                            refresh_models(&mut self.stack, &home);
                        }
                    },
                    _ => {
                        let changed = match *focus {
                            0 => edit(url, key),
                            1 => edit(model, key),
                            2 => {
                                if let KeyCode::Char(c) = code {
                                    if !key.modifiers.contains(KeyModifiers::CONTROL) {
                                        keyname.push(c.to_ascii_uppercase());
                                    }
                                    true
                                } else {
                                    edit(keyname, key)
                                }
                            }
                            _ => false,
                        };
                        if changed {
                            (*ok_billed, *ok_rebuild) = (false, false);
                        }
                    }
                }
            }
            Screen::ModelConfirm { ask, sel, .. } => match code {
                KeyCode::Up => up(sel, 2),
                KeyCode::Down => down(sel, 2),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    push_back = false;
                    if *sel == 0 {
                        match self.stack.last_mut() {
                            Some(Screen::ModelEdit { row, url, model, ok_billed, ok_rebuild, checking, .. }) => {
                                match ask {
                                    Ask::Billed(_) => *ok_billed = true,
                                    _ => *ok_rebuild = true,
                                }
                                match next_save_step(row, url, model, *ok_billed, *ok_rebuild) {
                                    Some(c) => then.push(c),
                                    None => *checking = true,
                                }
                            }
                            Some(Screen::DictationService { ok_leaves, checking, .. }) => (*ok_leaves, *checking) = (true, true),
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            Screen::Keys { sel, rows, .. } => {
                let n = rows.len() + 2;
                match code {
                    KeyCode::Up => up(sel, n),
                    KeyCode::Down => down(sel, n),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter => {
                        if *sel < rows.len() {
                            then.push(Screen::KeyValue { name: rows[*sel].0.clone(), input: String::new() });
                        } else if *sel == rows.len() {
                            then.push(Screen::KeyName { input: "MODEL_KEY_".into(), err: None });
                        } else {
                            push_back = false;
                        }
                    }
                    _ => {}
                }
            }
            Screen::KeyName { input, err } => match code {
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    let name = input.trim().to_string();
                    if secrets::ours(&name) {
                        *err = Some("Names starting PIONEER_ or S3_ are Pioneer's own; choose another.".into());
                    } else if !secrets::model_key_name(&name) {
                        *err = Some(MODEL_KEY_RULE.into());
                    } else {
                        push_back = false;
                        then.push(Screen::KeyValue { name, input: String::new() });
                    }
                }
                _ => {
                    if let KeyCode::Char(c) = code {
                        if !key.modifiers.contains(KeyModifiers::CONTROL) {
                            input.push(c.to_ascii_uppercase());
                        }
                    } else {
                        edit(input, key);
                    }
                    *err = None;
                }
            },
            Screen::KeyValue { name, input } => match code {
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    push_back = false;
                    let m = save_key(&home, name, input);
                    // Back to Keys, refreshed, with what happened.
                    while let Some(s) = self.stack.last() {
                        if matches!(s, Screen::Keys { .. }) {
                            break;
                        }
                        self.stack.pop();
                    }
                    if let Some(Screen::Keys { .. }) = self.stack.last() {
                        self.stack.pop();
                    }
                    then.push(keys_screen(&home, Some(m)));
                }
                _ => {
                    edit(input, key);
                }
            },
            Screen::Ports { sel, input, msg } => {
                let rows = port_rows(&config(&home));
                let n = rows.len() + 1;
                if let Some(text) = input {
                    match code {
                        KeyCode::Esc => *input = None,
                        KeyCode::Enter => {
                            let which = rows[*sel].1;
                            *msg = Some(match text.trim().parse::<u16>() {
                                Ok(p) => match actions::set_port(&home, which, p) {
                                    Ok(r) if r.all_ok() => (true, format!("Saved {p}.{}", r.steps.first().map(|s| format!(" {}.", s.label)).unwrap_or_default())),
                                    Ok(r) => (false, r.steps.last().map(|s| s.detail.clone()).unwrap_or_default()),
                                    Err(e) => (false, e.to_string()),
                                },
                                Err(_) => (false, format!("{} is not a port: 1024 to 65535", text.trim())),
                            });
                            *input = None;
                        }
                        KeyCode::Char(c) if c.is_ascii_digit() => text.push(c),
                        KeyCode::Backspace => {
                            text.pop();
                        }
                        _ => {}
                    }
                } else {
                    match code {
                        KeyCode::Up => up(sel, n),
                        KeyCode::Down => down(sel, n),
                        KeyCode::Esc => push_back = false,
                        KeyCode::Enter => {
                            if *sel >= rows.len() {
                                push_back = false;
                            } else {
                                *input = Some(String::new());
                                *msg = None;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Screen::Colours { sel, current, msg } => match code {
                KeyCode::Up => up(sel, 3),
                KeyCode::Down => down(sel, 3),
                KeyCode::Esc => push_back = false,
                KeyCode::Enter => {
                    if *sel == 2 {
                        push_back = false;
                    } else {
                        let (id, name) = COLOURS[*sel];
                        let r = write_setting(&home, Part::Gateway, "appearance.colours", json!(id));
                        *msg = Some(match r {
                            Ok(()) => {
                                *current = Ok(id.to_string());
                                (true, format!("{name} saved."))
                            }
                            Err(e) => (false, e),
                        });
                    }
                }
                _ => {}
            },
            Screen::Update { sel, latest } => {
                let installed = self.release();
                let newer = matches!(latest, Ok(l) if *l != installed);
                let n = if newer { 2 } else { 1 };
                match code {
                    KeyCode::Up => up(sel, n),
                    KeyCode::Down => down(sel, n),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter => {
                        if newer && *sel == 0 {
                            let l = latest.clone().unwrap_or_default();
                            self.stack.push(top);
                            self.job = Some(Job::Update { title: format!("{installed} → {l}") });
                            return;
                        }
                        push_back = false;
                    }
                    _ => {}
                }
            }
            Screen::Remove { sel } => {
                let parts: Vec<Part> = ALL.iter().copied().filter(|p| p.here(&config(&home))).collect();
                let n = if parts.is_empty() { 1 } else { parts.len() + 2 };
                match code {
                    KeyCode::Up => up(sel, n),
                    KeyCode::Down => down(sel, n),
                    KeyCode::Esc => push_back = false,
                    KeyCode::Enter => {
                        if parts.is_empty() || *sel == parts.len() + 1 {
                            push_back = false;
                        } else if *sel == parts.len() {
                            then.push(Screen::RemoveAll { sel: 0, delete_data: None, done: None });
                        } else {
                            then.push(Screen::RemoveOne { part: parts[*sel], sel: 0, done: None });
                        }
                    }
                    _ => {}
                }
            }
            Screen::RemoveOne { part, sel, done } => {
                if done.is_some() {
                    if matches!(code, KeyCode::Enter | KeyCode::Esc) {
                        self.exit_when_empty = true;
                        self.to_main();
                        return;
                    }
                } else {
                    match code {
                        KeyCode::Up => up(sel, 3),
                        KeyCode::Down => down(sel, 3),
                        KeyCode::Esc => push_back = false,
                        KeyCode::Enter => {
                            if *sel == 2 {
                                push_back = false;
                            } else {
                                *done = Some(actions::remove(&home, *part, *sel == 1).unwrap_or_else(|e| Report {
                                    failed: Some(e.to_string()),
                                    ..Default::default()
                                }));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Screen::RemoveAll { sel, delete_data, done } => {
                if done.is_some() {
                    if matches!(code, KeyCode::Enter | KeyCode::Esc) {
                        self.exit_when_empty = true;
                        self.to_main();
                        return;
                    }
                } else if delete_data.is_none() {
                    match code {
                        KeyCode::Up => up(sel, 3),
                        KeyCode::Down => down(sel, 3),
                        KeyCode::Esc => push_back = false,
                        KeyCode::Enter => {
                            if *sel == 2 {
                                push_back = false;
                            } else {
                                *delete_data = Some(*sel == 1);
                                *sel = 0;
                            }
                        }
                        _ => {}
                    }
                } else {
                    match code {
                        KeyCode::Up => up(sel, 2),
                        KeyCode::Down => down(sel, 2),
                        KeyCode::Esc => *delete_data = None,
                        KeyCode::Enter => {
                            let remove_root = *sel == 1;
                            *done = Some(
                                actions::remove_everything(&home, delete_data.unwrap_or(false), remove_root)
                                    .unwrap_or_else(|e| Report { failed: Some(e.to_string()), ..Default::default() }),
                            );
                            if remove_root {
                                self.exit_when_empty = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if push_back {
            self.stack.push(top);
        } else if self.stack.is_empty() {
            self.stack.push(Screen::Main { sel: 0 });
        }
        self.stack.extend(then);
        let _ = esc;
    }

    // ---------------------------------------------------------------- drawing

    pub fn lines(&self) -> Vec<Line<'static>> {
        let home = &self.home;
        let Some(top) = self.stack.last() else { return vec![] };
        let c = config(home);
        let mut l: Vec<Line<'static>> = Vec::new();
        match top {
            Screen::Main { sel } => {
                l.push(crumbs(&[]));
                let here = here_names(&c);
                l.push(Line::from(vec![
                    s(self.release(), MUTED),
                    s(" · ", DIM),
                    s(if here.is_empty() { "nothing on this machine yet".to_string() } else { format!("on this machine: {here}") }, MUTED),
                ]));
                l.push(blank());
                for (i, (name, what)) in MAIN.iter().enumerate() {
                    l.push(item(*sel == i, name, 17, vec![s(*what, if *sel == i { MUTED } else { DIM })]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · q quit"));
            }
            Screen::Install { sel } => {
                l.push(crumbs(&["Install"]));
                l.push(blank());
                let rows: [(&str, &str); 5] = [
                    ("All three on this machine (recommended)", ""),
                    (Part::Gateway.label(), Part::Gateway.blurb()),
                    (Part::Datalake.label(), Part::Datalake.blurb()),
                    (Part::MemoryBuilder.label(), Part::MemoryBuilder.blurb()),
                    ("Back", ""),
                ];
                for (i, (name, what)) in rows.iter().enumerate() {
                    l.push(item(*sel == i, name, 17, vec![s(*what, if *sel == i { MUTED } else { DIM })]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::AskAddress { flow, input, failed, sel } => {
                l.push(crumbs(&["Install", &flow.title]));
                l.push(blank());
                if failed.is_none() {
                    if flow.parts.iter().any(|p| p.requires_datalake()) {
                        l.push(plain("It summarizes and indexes the chats a Memory store saves,"));
                        l.push(plain("and there is none on this machine."));
                    } else {
                        l.push(plain("Your chats are saved by a Memory store,"));
                        l.push(plain("and there is none on this machine. Leave it blank to run without one."));
                    }
                }
                l.push(Line::from(b("Where is your Memory store?", FG)));
                l.push(input_line(input, false, failed.is_none()));
                if let Some(addr) = failed {
                    let shown = addr.trim_start_matches("http://").to_string();
                    let host = shown.split(':').next().unwrap_or("").to_string();
                    l.push(blank());
                    l.push(Line::from(s(format!("No Memory store answers at {shown}."), RED)));
                    l.push(plain(format!("On {host}, check it is running: pioneer ›")));
                    l.push(plain("Settings › Services. Nothing was downloaded."));
                    l.push(blank());
                    for (i, name) in ["Try again", "Another address", "Back to the main menu"].iter().enumerate() {
                        l.push(item(*sel == i, name, 0, vec![]));
                    }
                    l.push(blank());
                    l.push(hint("↑↓ move · enter choose · esc back"));
                } else {
                    l.push(blank());
                    l.push(hint("enter go on · esc back"));
                }
            }
            Screen::Logout { yes, .. } => {
                l.push(crumbs(&["Install", "After you log out"]));
                l.push(blank());
                l.push(Line::from(b("Keep your services running after you log out?", FG)));
                l.push(plain("Your agents keep working while you are away."));
                l.push(dim("Linux may ask for your password."));
                l.push(blank());
                let on = |t: &str, chosen: bool| {
                    if chosen {
                        Span::styled(format!(" {t} "), ratatui::style::Style::new().bg(BLUE).fg(BG).add_modifier(ratatui::style::Modifier::BOLD))
                    } else {
                        Span::styled(format!(" {t} "), ratatui::style::Style::new().bg(ratatui::style::Color::Rgb(0x24, 0x28, 0x3b)).fg(TEXT))
                    }
                };
                l.push(Line::from(vec![s("    ", TEXT), on("Yes", *yes), s("   ", TEXT), on("No", !*yes)]));
                l.push(blank());
                l.push(hint("←→ move · enter choose"));
            }
            Screen::Result { crumbs: cr, report, retry, sel } => {
                let refs: Vec<&str> = cr.iter().map(String::as_str).collect();
                l.push(crumbs(&refs));
                l.push(blank());
                for st in &report.steps {
                    l.push(step(st.ok, &st.label, &st.detail, st.depth));
                }
                if let Some(f) = &report.failed {
                    l.push(blank());
                    for w in wrap(f, 60) {
                        l.push(plain(w));
                    }
                    l.push(blank());
                    let mut opts = vec![];
                    if retry.is_some() {
                        opts.push("Try again");
                    }
                    opts.push("Back to the main menu");
                    for (i, o) in opts.iter().enumerate() {
                        l.push(item(*sel == i, o, 0, vec![]));
                    }
                    l.push(blank());
                    l.push(hint("↑↓ move · enter choose · esc back"));
                } else {
                    if !report.notes.is_empty() {
                        l.push(blank());
                    }
                    for n in &report.notes {
                        l.push(Line::from(s(n.clone(), if n.starts_with("Next") { FG } else { CYAN })));
                    }
                    l.push(blank());
                    l.push(hint("enter back to the main menu"));
                }
            }
            Screen::Settings { sel } => {
                l.push(crumbs(&["Settings"]));
                l.push(blank());
                for (i, (name, what)) in SETTINGS.iter().enumerate() {
                    l.push(item(*sel == i, name, 16, vec![s(*what, if *sel == i { MUTED } else { DIM })]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Services { sel } => {
                l.push(crumbs(&["Settings", "Services"]));
                l.push(blank());
                l.push(dim(format!("  {}{}{}{}", pad("Service", 27), pad("State", 15), pad("Where", 14), "Address")));
                for (i, p) in ALL.iter().enumerate() {
                    let (state, place, addr) = service_summary(&c, *p);
                    l.push(item(
                        *sel == i,
                        p.service_name(),
                        27,
                        vec![
                            Span::styled(pad(&format!("● {state}"), 15), dot(&state).style),
                            s(pad(&place, 14), MUTED),
                            s(addr, if *sel == i { MUTED } else { DIM }),
                        ],
                    ));
                }
                l.push(item(*sel == 3, "Back", 0, vec![]));
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Service { part, sel, msg } => {
                l.push(crumbs(&["Settings", "Services", part.service_name()]));
                l.push(blank());
                let st = system::unit_state(part.unit());
                let mut state = vec![s("State    ", MUTED), dot(st.word())];
                let since = if st.running() && !st.since.is_empty() { format!("  since {} ·", st.since) } else { " ·".into() };
                state.push(s(format!("{since} this machine · {}", part.shown_address(&c)), MUTED));
                l.push(Line::from(state));
                if *part == Part::Datalake {
                    for (i, (unit, name, addr)) in [
                        ("pioneer-seaweedfs.service", "SeaweedFS", format!("127.0.0.1:{}", c.seaweedfs.s3_port)),
                        ("pioneer-seaweedfs-admin.service", "its admin", format!("127.0.0.1:{}", c.seaweedfs.admin_port)),
                        ("pioneer-seaweedfs-worker.service", "its worker", String::new()),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let u = system::unit_state(unit);
                        l.push(Line::from(vec![
                            s(if i == 0 { "Parts    " } else { "         " }, MUTED),
                            s(pad(name, 10), FG),
                            dot(u.word()),
                            s(format!("  {addr}"), MUTED),
                        ]));
                    }
                }
                l.push(blank());
                let linger = system::lingering();
                for (i, r) in service_rows(st.running()).iter().enumerate() {
                    let rest = match *r {
                        "Starts on its own after logout" => vec![s(if linger { "yes" } else { "no" }, if linger { GREEN } else { AMBER })],
                        "Reachable from your other machines" => {
                            let on = part.reachable(&c);
                            vec![s(if on { "on" } else { "off" }, if on { AMBER } else { MUTED })]
                        }
                        _ => vec![],
                    };
                    let w = if rest.is_empty() { 0 } else { 36 };
                    l.push(item(*sel == i, r, w, rest));
                }
                l.extend(msg_line(msg));
                l.push(blank());
                l.push(dim("Last log lines"));
                let logs = system::last_log_lines(part.unit(), 4);
                if logs.is_empty() {
                    l.push(dim("(none yet)"));
                }
                for (t, m) in logs {
                    l.push(Line::from(vec![s(format!("{t} "), DIM), s(m, MUTED)]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Reachable { part, sel } => {
                l.push(crumbs(&["Settings", "Services", part.service_name(), "Reachable"]));
                l.push(blank());
                l.push(Line::from(b(format!("Make {} reachable from your other machines?", part.service_name()), FG)));
                l.push(blank());
                let risk = if *part == Part::Gateway {
                    [
                        "not only on this machine. Pioneer 0.1.0 has no login: anyone on a",
                        "network that can reach this port can run agents and commands as",
                        "your user.",
                    ]
                } else {
                    ["not only on this machine. Pioneer 0.1.0 has no login: anything on", "that network can reach it.", ""]
                };
                l.push(Line::from(s(
                    format!("Turned on, it listens on this machine's network at {}:{},", crate::parts::hostname(), part.port(&c)),
                    AMBER,
                )));
                for w in risk.into_iter().filter(|w| !w.is_empty()) {
                    l.push(Line::from(s(w, AMBER)));
                }
                l.push(blank());
                l.push(plain("Use a private network you trust, such as a Tailscale tailnet: its"));
                l.push(plain("access rules decide which of your machines get in, and it encrypts"));
                l.push(plain("between them. Never turn this on over guest or public Wi-Fi."));
                l.push(blank());
                l.push(item(*sel == 0, "Turn it on", 0, vec![]));
                l.push(item(*sel == 1, "Leave it off", 0, vec![]));
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Elsewhere { part, sel, input, msg } => {
                l.push(crumbs(&["Settings", "Services", part.service_name()]));
                l.push(blank());
                let (state, place, addr) = service_summary(&c, *part);
                l.push(Line::from(vec![s("State    ", MUTED), dot(&state), s(format!(" · {place} · {addr}"), MUTED)]));
                l.push(blank());
                if let Some(text) = input {
                    l.push(Line::from(b(format!("Where is {}?", part.service_name()), FG)));
                    l.push(input_line(text, false, true));
                    l.push(blank());
                    l.push(hint("enter save · esc back"));
                } else {
                    l.push(item(*sel == 0, "Its address", 14, vec![s(if addr.is_empty() { "none".to_string() } else { addr.clone() }, MUTED)]));
                    l.push(item(*sel == 1, "Install it here", 0, vec![]));
                    l.push(item(*sel == 2, "Back", 0, vec![]));
                    l.extend(msg_line(msg));
                    l.push(blank());
                    l.push(hint("↑↓ move · enter choose · esc back"));
                }
            }
            Screen::Models { sel, rows, note, status, local, dictation: view } => {
                l.push(crumbs(&["Settings", "Model services"]));
                l.push(blank());
                l.push(plain("Your memory already saves every chat, with no model needed."));
                l.push(plain("Connect up to two optional services to add summaries and search:"));
                l.push(blank());
                l.push(dim(format!("  {}{}{}", pad("Service", 14), pad("Address", 29), "State")));
                let off = local.is_some() as usize;
                if let Some(st) = local {
                    let (address, state) = local_row(*st);
                    l.push(item(*sel == 0, "Local models", 14, [vec![s(pad(address, 29), MUTED)], state].concat()));
                }
                for (i, r) in rows.iter().enumerate() {
                    let address = if r.custom {
                        "Custom (per-task)".to_string()
                    } else if r.place().is_some() {
                        short_url(&r.field("url"))
                    } else {
                        "—".into()
                    };
                    let mut rest = vec![s(pad(&address, 29), MUTED)];
                    rest.extend(slot_state(r));
                    if let Some(host) = &r.elsewhere {
                        rest.push(s(format!(" · on {host}"), DIM));
                    }
                    l.push(item(*sel == i + off, &r.label, 14, rest));
                }
                let (address, state) = dictation_row(view);
                l.push(item(*sel == rows.len() + off, "Dictation", 14, [vec![s(pad(&address, 29), MUTED)], state].concat()));
                l.push(item(*sel == rows.len() + off + 1, "Advanced", 14, vec![s("per-task choices", MUTED)]));
                l.push(item(*sel == rows.len() + off + 2, "Back", 0, vec![]));
                l.push(blank());
                l.push(plain(status.clone()));
                if local.is_some() {
                    l.push(blank());
                    l.push(plain("Two ways: let Pioneer run local models for you (Local models), or"));
                    l.push(plain("connect your own OpenAI-compatible service (Summarizer, Embedder)."));
                } else if rows.iter().any(|r| r.place().is_none()) {
                    l.push(blank());
                    l.push(plain("Not sure what to use? Choose Summarizer or Embedder for a starting point."));
                }
                if !note.is_empty() {
                    l.push(blank());
                    for n in note {
                        for w in wrap(n, 78) {
                            l.push(plain(w));
                        }
                    }
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::LocalSetup { sel, plan, replaces } => {
                l.push(crumbs(&["Settings", "Model services", "Local models"]));
                l.push(blank());
                local_setup_lines(&mut l, *sel, plan, replaces);
            }
            Screen::LocalLicences { lines, top, speech } => {
                if *speech {
                    l.push(crumbs(&["Settings", "Model services", "Dictation", "License"]));
                    l.push(blank());
                    l.push(plain("The upstream license for the speech model above (CC-BY-4.0)."));
                } else {
                    l.push(crumbs(&["Settings", "Model services", "Local models", "Licences"]));
                    l.push(blank());
                    l.push(plain("Upstream licences for the models and runner above (Apache-2.0 and MIT)."));
                }
                l.push(blank());
                for line in lines.iter().skip(*top).take(30) {
                    l.push(plain(line.clone()));
                }
                l.push(blank());
                l.push(hint(&format!("↑↓ scroll · pgup/pgdn page · esc back   ({} of {})", (*top + 1).min(lines.len()), lines.len())));
            }
            Screen::LocalManage { sel, state, size, why } => {
                l.push(crumbs(&["Settings", "Model services", "Local models"]));
                l.push(blank());
                l.push(plain(match state {
                    LocalState::On => "Local models are running on this machine (free).",
                    LocalState::Downloaded => "Local models are downloaded and turned off.",
                    LocalState::NoGraphics => "Local models stopped: llama.cpp could not use this machine's graphics card.",
                    _ => "Local models are turned on, but not running; see Settings › Services.",
                }));
                if let Some(why) = why {
                    for w in wrap(why, 78) {
                        l.push(dim(w));
                    }
                    l.push(blank());
                }
                l.push(plain("Your saved chats are never touched by either choice below."));
                l.push(blank());
                let first = if *state == LocalState::Downloaded {
                    ("Turn back on", "start running again (already downloaded)".to_string())
                } else if *state == LocalState::NoGraphics {
                    ("Run on the CPU", "the same models, slower summaries; nothing to download".to_string())
                } else {
                    ("Turn off", format!("stop running; keep downloaded files (~{})", size_words(*size)))
                };
                l.push(item(*sel == 0, first.0, 20, vec![s(first.1, MUTED)]));
                l.push(item(*sel == 1, "Delete model files", 20, vec![s(format!("stop running and free about {} of disk space", size_words(*size)), MUTED)]));
                l.push(item(*sel == 2, "Back", 0, vec![]));
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Dictation { sel, view, msg, busy } => {
                l.push(crumbs(&["Settings", "Model services", "Dictation"]));
                l.push(blank());
                dictation_lines(&mut l, *sel, view, msg, *busy);
            }
            Screen::DictationSetup { sel, plan } => {
                l.push(crumbs(&["Settings", "Model services", "Dictation"]));
                l.push(blank());
                dictation_setup_lines(&mut l, *sel, plan);
            }
            Screen::DictationService { url, model, key, focus, msg, checking, .. } => {
                l.push(crumbs(&["Settings", "Model services", "Dictation", "Your service"]));
                l.push(blank());
                l.push(plain("Works with any OpenAI-compatible speech-to-text service."));
                l.push(plain("Your voice audio is sent to it each time you dictate."));
                l.push(blank());
                l.push(field_line("Address", url, *focus == 0));
                l.push(dim(format!("{}(e.g. https://api.example.com/v1/audio/transcriptions)", " ".repeat(11))));
                l.push(field_line("Model", model, *focus == 1));
                l.push(field_line("Key name", key, *focus == 2));
                l.push(dim(format!("{}(blank for a service with no key; e.g. {})", " ".repeat(11), dictation::KEY)));
                l.push(dim(format!("{}the name of a key saved in Settings › Keys, not the key itself", " ".repeat(11))));
                if url.trim().starts_with("http://") || url.trim().starts_with("https://") {
                    let place = place_of(url.trim(), "");
                    l.push(blank());
                    l.push(Line::from(vec![s(" ".repeat(11), TEXT), s(place.label(), if place.leaves() { AMBER } else { MUTED })]));
                }
                if *checking {
                    l.push(blank());
                    l.push(Line::from(vec![b("  … ", BLUE), s("Saving and restarting the Editor…", FG)]));
                }
                l.extend(msg_line(msg));
                l.push(blank());
                l.push(item(*focus == 3, "Save", 0, vec![]));
                l.push(item(*focus == 4, "Back", 0, vec![]));
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Advanced { sel, rows, note } => {
                l.push(crumbs(&["Settings", "Model services", "Advanced"]));
                l.push(blank());
                l.push(plain("Each task can use its own service instead of its slot's."));
                l.push(blank());
                l.push(dim(format!("  {}{}", pad("Task", 19), "Uses")));
                for (i, r) in rows.iter().enumerate() {
                    let mut rest = vec![s(r.uses.clone(), MUTED)];
                    if let Some(host) = &r.elsewhere {
                        rest.push(s(format!(" · on {host}"), DIM));
                    }
                    l.push(item(*sel == i, &r.label, 19, rest));
                }
                l.push(item(*sel == rows.len(), "Back", 0, vec![]));
                if !note.is_empty() {
                    l.push(blank());
                    for n in note {
                        for w in wrap(n, 78) {
                            l.push(plain(w));
                        }
                    }
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::ModelEdit { row, url, model, key, focus, msg, checking, .. } => {
                if row.is_slot() {
                    l.push(crumbs(&["Settings", "Model services", &row.label]));
                } else {
                    l.push(crumbs(&["Settings", "Model services", "Advanced", &row.label]));
                }
                l.push(blank());
                for w in slot_intro(row) {
                    l.push(plain(w));
                }
                if row.custom {
                    l.push(blank());
                    l.push(plain("Its tasks use different services now (set under Advanced)."));
                    l.push(plain("Saving here gives all of them this one."));
                }
                l.push(blank());
                l.push(field_line("Address", url, *focus == 0));
                l.push(field_line("Model", model, *focus == 1));
                l.push(field_line("Key name", key, *focus == 2));
                l.push(dim(format!("{}(optional; blank for local services; e.g. MODEL_KEY_OPENAI)", " ".repeat(11))));
                l.push(dim(format!("{}the name of a key saved in Settings › Keys, not the key itself", " ".repeat(11))));
                if url.trim().starts_with("http://") || url.trim().starts_with("https://") {
                    let place = place_of(url.trim(), model.trim());
                    let colour = if place.leaves() {
                        AMBER
                    } else if place == Place::LocalOllama {
                        GREEN
                    } else {
                        MUTED
                    };
                    l.push(blank());
                    l.push(Line::from(vec![s(" ".repeat(11), TEXT), s(place.label(), colour)]));
                }
                if row.is_slot() {
                    l.push(blank());
                    for w in starter_hint(row) {
                        l.push(plain(w));
                    }
                }
                if *checking {
                    l.push(blank());
                    l.push(Line::from(vec![
                        b("  … ", BLUE),
                        s(
                            if row.is_embedder() {
                                "Checking the embedder: one test call, up to 12 seconds."
                            } else {
                                "Saving…"
                            },
                            FG,
                        ),
                    ]));
                }
                l.extend(msg_line(msg));
                l.push(blank());
                for (i, ch) in edit_choices(row).iter().enumerate() {
                    l.push(item(*focus == 3 + i, ch.label(), 0, vec![]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::ModelConfirm { label, ask, sel } => {
                l.push(crumbs(&["Settings", "Model services", label]));
                l.push(blank());
                let (lines, yes, no): (Vec<String>, &str, &str) = match ask {
                    Ask::Billed(lines) => {
                        let mut v = lines.clone();
                        v.push(String::new());
                        v.push("Turn it on?".into());
                        (v, "Yes, send my chats to it", "No, go back")
                    }
                    Ask::Speech(lines) => {
                        let mut v = lines.clone();
                        v.push(String::new());
                        v.push("Turn it on?".into());
                        (v, "Yes, send my speech to it", "No, go back")
                    }
                    Ask::Rebuild => (
                        vec![
                            "Changing the model rebuilds your search: every saved chat is embedded".into(),
                            "again with the new model. Your chats are kept; search fills back in as".into(),
                            "it goes.".into(),
                        ],
                        "Change it and rebuild search",
                        "Keep the current model",
                    ),
                };
                for w in lines {
                    l.push(if w.is_empty() { blank() } else { plain(w) });
                }
                l.push(blank());
                l.push(item(*sel == 0, yes, 0, vec![]));
                l.push(item(*sel == 1, no, 0, vec![]));
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Keys { sel, rows, msg } => {
                l.push(crumbs(&["Settings", "Keys"]));
                l.push(blank());
                l.push(plain("Names only here; values stay in ~/.pioneer/secrets."));
                l.push(blank());
                for (i, (name, set)) in rows.iter().enumerate() {
                    l.push(item(*sel == i, name, 20, vec![s(if *set { "set" } else { "not set" }, if *set { GREEN } else { AMBER })]));
                }
                l.push(item(*sel == rows.len(), "Add a key", 0, vec![]));
                l.push(item(*sel == rows.len() + 1, "Back", 0, vec![]));
                l.extend(msg_line(msg));
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::KeyName { input, err } => {
                l.push(crumbs(&["Settings", "Keys", "Add a key"]));
                l.push(blank());
                l.push(Line::from(b("Its name", FG)));
                l.push(input_line(input, false, true));
                l.push(dim("a model service's key: MODEL_KEY_ then upper case letters, digits and _, e.g. MODEL_KEY_NARRATOR"));
                if let Some(e) = err {
                    l.push(Line::from(s(e.clone(), RED)));
                }
                l.push(blank());
                l.push(hint("enter go on · esc back"));
            }
            Screen::KeyValue { name, input } => {
                l.push(crumbs(&["Settings", "Keys"]));
                l.push(blank());
                l.push(Line::from(b(format!("Value for {name}"), FG)));
                l.push(input_line(input, true, true));
                l.push(dim("hidden as you type · only you can read it"));
                l.push(blank());
                l.push(hint("enter save · esc back"));
            }
            Screen::Ports { sel, input, msg } => {
                l.push(crumbs(&["Settings", "Ports"]));
                l.push(blank());
                let rows = port_rows(&c);
                if rows.is_empty() {
                    l.push(plain("Nothing is installed on this machine yet."));
                } else if ALL.iter().any(|p| p.here(&c) && p.reachable(&c)) {
                    l.push(plain("Each service listens on this machine only, unless it is reachable."));
                } else {
                    l.push(plain("Each service listens on this machine only."));
                }
                l.push(blank());
                for (i, (label, which)) in rows.iter().enumerate() {
                    let value = match input {
                        Some(t) if *sel == i => vec![s(t.clone(), FG), s("▏", BLUE)],
                        _ => vec![s(which.get(&c).to_string(), MUTED)],
                    };
                    l.push(item(*sel == i, label, 27, value));
                }
                l.push(item(*sel == rows.len(), "Back", 0, vec![]));
                l.extend(msg_line(msg));
                l.push(blank());
                l.push(plain("A change restarts that service."));
                l.push(hint(if input.is_some() { "type the port · enter save · esc back" } else { "↑↓ move · enter choose · esc back" }));
            }
            Screen::Colours { sel, current, msg } => {
                l.push(crumbs(&["Settings", "Colours"]));
                l.push(blank());
                l.push(plain("The Editor's colours."));
                l.push(blank());
                for (i, (id, name)) in COLOURS.iter().enumerate() {
                    let in_use = matches!(current, Ok(c) if c == id);
                    l.push(item(*sel == i, name, 14, vec![s(if in_use { "in use" } else { "" }, GREEN)]));
                }
                l.push(item(*sel == 2, "Back", 0, vec![]));
                if let Err(e) = current {
                    l.push(blank());
                    l.push(Line::from(s(e.clone(), AMBER)));
                }
                l.extend(msg_line(msg));
                l.push(blank());
                l.push(plain("The Editor changes at its next refresh."));
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Update { sel, latest } => {
                l.push(crumbs(&["Update"]));
                l.push(blank());
                let installed = self.release();
                l.push(Line::from(vec![s("Installed  ", MUTED), s(installed.clone(), FG)]));
                match latest {
                    Ok(v) => l.push(Line::from(vec![s("Latest     ", MUTED), s(v.clone(), FG)])),
                    Err(e) => l.push(Line::from(vec![s("Latest     ", MUTED), s(e.clone(), AMBER)])),
                }
                let here = here_names(&c);
                l.push(Line::from(vec![s("Here       ", MUTED), s(if here.is_empty() { "nothing yet".into() } else { here }, FG)]));
                l.push(blank());
                let newer = matches!(latest, Ok(v) if *v != installed);
                if newer {
                    l.push(item(*sel == 0, "Update everything on this machine", 0, vec![]));
                    l.push(item(*sel == 1, "Back", 0, vec![]));
                } else {
                    if latest.is_ok() {
                        l.push(plain("This machine has the latest release."));
                        l.push(blank());
                    }
                    l.push(item(*sel == 0, "Back", 0, vec![]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::Remove { sel } => {
                l.push(crumbs(&["Remove"]));
                l.push(blank());
                let parts: Vec<Part> = ALL.iter().copied().filter(|p| p.here(&c)).collect();
                if parts.is_empty() {
                    l.push(plain("Nothing is installed on this machine."));
                    l.push(blank());
                    l.push(item(*sel == 0, "Back", 0, vec![]));
                } else {
                    for (i, p) in parts.iter().enumerate() {
                        l.push(item(*sel == i, p.label(), 0, vec![]));
                    }
                    l.push(item(*sel == parts.len(), "Everything on this machine", 0, vec![]));
                    l.push(item(*sel == parts.len() + 1, "Back", 0, vec![]));
                }
                l.push(blank());
                l.push(hint("↑↓ move · enter choose · esc back"));
            }
            Screen::RemoveOne { part, sel, done } => {
                l.push(crumbs(&["Remove", part.label()]));
                l.push(blank());
                l.push(plain("Stops it, and deletes its programs and service file."));
                l.push(plain(match part {
                    Part::Datalake => "Its data is your conversations. Keep it?",
                    _ => "Keep its data?",
                }));
                l.push(blank());
                let folder = format!("~/.pioneer/data/{}", part.data_folder());
                l.push(item(*sel == 0 && done.is_none(), "Keep the data", 18, vec![s(folder, MUTED)]));
                l.push(item(*sel == 1 && done.is_none(), "Delete it too", 0, vec![]));
                l.push(item(*sel == 2 && done.is_none(), "Back", 0, vec![]));
                if let Some(r) = done {
                    l.push(blank());
                    l.extend(report_lines(r, *part));
                    l.push(blank());
                    l.push(hint(if config(home).nothing_here() { "enter leave: nothing is left on this machine" } else { "enter back to the main menu" }));
                } else {
                    l.push(blank());
                    l.push(hint("↑↓ move · enter choose · esc back"));
                }
            }
            Screen::RemoveAll { sel, delete_data, done } => {
                l.push(crumbs(&["Remove", "Everything on this machine"]));
                l.push(blank());
                l.push(plain(format!("Stops {}, and deletes their programs and service files.", if here_names(&c).is_empty() { "every service".to_string() } else { here_names(&c) })));
                if delete_data.is_none() {
                    l.push(plain("Their data is your conversations and your memory. Keep it?"));
                    l.push(blank());
                    l.push(item(*sel == 0, "Keep the data", 18, vec![s("~/.pioneer/data", MUTED)]));
                    l.push(item(*sel == 1, "Delete it too", 0, vec![]));
                    l.push(item(*sel == 2, "Back", 0, vec![]));
                } else if done.is_none() {
                    l.push(blank());
                    l.push(plain("Remove ~/.pioneer entirely too? Your settings, keys and this menu go,"));
                    l.push(plain("and its data with it."));
                    l.push(blank());
                    l.push(item(*sel == 0, "Keep ~/.pioneer", 0, vec![]));
                    l.push(item(*sel == 1, "Remove ~/.pioneer entirely", 0, vec![]));
                }
                if let Some(r) = done {
                    l.push(blank());
                    for st in &r.steps {
                        l.push(step(st.ok, &st.label, &st.detail, st.depth));
                    }
                    if let Some(f) = &r.failed {
                        l.push(Line::from(s(f.clone(), RED)));
                    }
                    l.push(blank());
                    l.push(hint("enter leave: nothing is left on this machine"));
                } else {
                    l.push(blank());
                    l.push(hint("↑↓ move · enter choose · esc back"));
                }
            }
        }
        l
    }
}

// -------------------------------------------------------------------- helpers for the screens

fn input_line(value: &str, hidden: bool, focused: bool) -> Line<'static> {
    input(value, hidden, focused)
}

fn service_rows(running: bool) -> Vec<&'static str> {
    let mut rows = if running { vec!["Restart", "Stop"] } else { vec!["Start"] };
    rows.extend(["Starts on its own after logout", "Reachable from your other machines", "Back"]);
    rows
}

fn past(verb: &str) -> &'static str {
    match verb {
        "restart" => "Restarted",
        "start" => "Started",
        _ => "Stopped",
    }
}

/// (state, where, address) for Settings › Services.
pub fn service_summary(c: &Config, part: Part) -> (String, String, String) {
    if part.here(c) {
        let st = system::unit_state(part.unit());
        (st.word().to_string(), "this machine".into(), part.shown_address(c))
    } else if let Some(base) = part.base_url(c) {
        let shown = part.shown_address(c);
        let host = shown.split(':').next().unwrap_or("").to_string();
        let state = if client::part_answers(part, &base) { "answers" } else { "not answering" };
        (state.into(), host, shown)
    } else {
        ("not installed".into(), "—".into(), String::new())
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

fn report_lines(r: &Report, _part: Part) -> Vec<Line<'static>> {
    let mut l = Vec::new();
    for st in &r.steps {
        l.push(step(st.ok, &st.label, &st.detail, st.depth));
    }
    if let Some(f) = &r.failed {
        l.push(Line::from(s(f.clone(), RED)));
    }
    l
}

fn latest_release(home: &Home) -> Result<String, String> {
    actions::latest_list(home).map(|(l, _)| l.release).map_err(|e| plain_list_error(&format!("{e:#}")))
}

/// What a stranger reads when the latest release cannot be checked: why, in plain words, never the raw chain.
fn plain_list_error(e: &str) -> String {
    let lower = e.to_ascii_lowercase();
    if lower.contains("no version list at") {
        "nothing is installed yet, so there is nothing to update".into()
    } else if ["dns", "connect", "timed out", "network", "resolve", "unreachable"].iter().any(|w| lower.contains(w)) {
        "cannot reach the release page: check this machine's internet connection".into()
    } else {
        "cannot read the latest release right now; try again later".into()
    }
}

fn bearer_for(home: &Home, c: &Config, part: Part) -> Option<String> {
    match part {
        Part::Gateway => client::gateway_secret(home, c),
        Part::Datalake => client::datalake_secret(home, c),
        _ => None,
    }
}

/// Writes one setting through the settings calls of the service that owns it.
fn write_setting(home: &Home, part: Part, key: &str, value: Value) -> Result<(), String> {
    let c = config(home);
    let Some(base) = part.base_url(&c) else {
        return Err(format!("{} isn't installed: Install it from the main menu.", part.title()));
    };
    let bearer = bearer_for(home, &c, part);
    let rev = match client::get_settings(&base, bearer.as_deref()) {
        Answer::Ok(l) => l.rev,
        _ => 0,
    };
    match client::put_setting(&base, key, value, rev, bearer.as_deref()) {
        Answer::Ok(_) => Ok(()),
        Answer::Refused { code, message } => Err(client::refusal_words(&part.title(), &code, &message)),
        Answer::Stale => Err(client::refusal_words(&part.title(), "stale", "")),
        Answer::NoAnswer(_) => Err(format!(
            "{} at {} does not answer; the change was not saved.",
            part.title(),
            base.trim_start_matches("http://")
        )),
    }
}

fn colours_screen(home: &Home) -> Screen {
    let c = config(home);
    let current = match Part::Gateway.base_url(&c) {
        None => Err("The Editor isn't installed: Install it from the main menu.".to_string()),
        Some(base) => match client::get_settings(&base, bearer_for(home, &c, Part::Gateway).as_deref()) {
            Answer::Ok(l) => match l.value("appearance.colours").and_then(Value::as_str) {
                Some(v) => Ok(v.to_string()),
                None => Err("The Editor does not list appearance.colours yet.".to_string()),
            },
            Answer::Refused { code, message } => Err(client::refusal_words("The Editor", &code, &message)
                .replace("refused the change", "did not show its settings")),
            Answer::Stale => Err("stale".into()),
            Answer::NoAnswer(_) => Err(format!(
                "The Editor at {} does not answer.",
                base.trim_start_matches("http://")
            )),
        },
    };
    let sel = match &current {
        Ok(v) => COLOURS.iter().position(|(id, _)| id == v).unwrap_or(0),
        Err(_) => 0,
    };
    Screen::Colours { sel, current, msg: None }
}

/// The Summarizer's tasks: one setting fills all three.
const SUMMARIZER_TASKS: [&str; 3] = ["narrator", "summarizer", "titler"];

/// How the store's task types show under Advanced. A task type the release adds shows under its own name:
/// the list is the Datalake Service's, an open one.
const TASK_NAMES: [(&str, &str); 4] = [
    ("narrator", "Chat write-ups"),
    ("summarizer", "Summaries"),
    ("titler", "Titles"),
    ("node_miner", "Things and links"),
];

const MODEL_KEY_RULE: &str =
    "A model service's key is named MODEL_KEY_ then upper case letters, digits and _, e.g. MODEL_KEY_NARRATOR.";

fn key_is_set(secrets: &Secrets, name: &str) -> bool {
    secrets.is_set(name) || std::env::var(name).is_ok_and(|v| !v.is_empty())
}

/// `http://127.0.0.1:11434/v1/chat/completions` → `127.0.0.1:11434/v1/chat/…`, to fit its column.
fn short_url(url: &str) -> String {
    let u = url.trim_start_matches("http://").trim_start_matches("https://");
    if u.chars().count() <= 24 { u.to_string() } else { format!("{}…", u.chars().take(23).collect::<String>()) }
}

/// Where a model service is, from its address and model: what the screens say, whether it is billed, and whether
/// saving it asks first (it sends the chats off this machine and the person's network).
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Ollama on this machine (its own port, 11434), running the model here.
    LocalOllama,
    /// Anything else on this machine. It may pass the calls on elsewhere; the address alone can't tell.
    LocalEndpoint,
    /// An Ollama Cloud model (`:cloud` or `-cloud`), through the Ollama at that machine (`None`: this one).
    OllamaCloud(Option<String>),
    /// Another machine on the person's own network.
    Network(String),
    /// Any other machine.
    Remote(String),
}

impl Place {
    /// Billed for certain: Ollama Cloud. A remote endpoint may bill too; saving one asks either way.
    pub fn billed(&self) -> bool {
        matches!(self, Place::OllamaCloud(_))
    }
    /// The chats leave this machine and the person's network: saving asks first.
    pub fn leaves(&self) -> bool {
        matches!(self, Place::OllamaCloud(_) | Place::Remote(_))
    }
    /// The line under the address.
    pub fn label(&self) -> String {
        match self {
            Place::LocalOllama => "Local Ollama · runs on this machine".into(),
            Place::LocalEndpoint => "Local endpoint · on this machine; it may pass calls on elsewhere".into(),
            Place::OllamaCloud(None) => "Ollama Cloud · billed · through Ollama on this machine".into(),
            Place::OllamaCloud(Some(h)) => format!("Ollama Cloud · billed · through Ollama on {h}"),
            Place::Network(h) => format!("Network endpoint · {h}"),
            Place::Remote(h) => format!("Remote endpoint · {h} · its provider may bill you"),
        }
    }
    /// In a row's state.
    fn short(&self) -> &'static str {
        match self {
            Place::LocalOllama => "Local Ollama",
            Place::LocalEndpoint => "Local endpoint",
            Place::OllamaCloud(_) => "Ollama Cloud · billed",
            Place::Network(_) => "Network endpoint",
            Place::Remote(_) => "Remote endpoint",
        }
    }
}

/// The machine and port in a model service's address: `https://api.example.com:8443/v1` → (`api.example.com`, 8443).
/// No port: the scheme's own.
fn url_host_port(url: &str) -> (String, u16) {
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", url));
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport.rsplit_once('@').map(|x| x.1).unwrap_or(hostport);
    let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
        let (h, after) = v6.split_once(']').unwrap_or((v6, ""));
        (h, after.strip_prefix(':'))
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    let default = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
    (host.to_ascii_lowercase(), port.and_then(|p| p.parse().ok()).unwrap_or(default))
}

/// An Ollama model that runs in Ollama Cloud: its tag is `cloud` or ends `-cloud` (`deepseek-v4.1-flash:cloud`).
fn ollama_cloud_model(model: &str) -> bool {
    model.trim().rsplit_once(':').is_some_and(|(_, tag)| {
        let tag = tag.to_ascii_lowercase();
        tag == "cloud" || tag.ends_with("-cloud")
    })
}

/// A machine on the person's own network: a private, shared (100.64/10, as Tailscale uses) or link-local address,
/// a unique-local IPv6 one, or a name that is only meaningful there.
fn on_own_network(host: &str) -> bool {
    use std::net::IpAddr;
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.is_private() || a.is_link_local() || (a.octets()[0] == 100 && (64..=127).contains(&a.octets()[1])),
        Ok(IpAddr::V6(a)) => (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => {
            !host.is_empty()
                && (!host.contains('.') || [".local", ".lan", ".home.arpa", ".internal", ".ts.net"].iter().any(|s| host.ends_with(s)))
        }
    }
}

pub fn place_of(url: &str, model: &str) -> Place {
    let (host, port) = url_host_port(url.trim());
    let this_machine = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
    match (this_machine, ollama_cloud_model(model)) {
        (true, true) => Place::OllamaCloud(None),
        (true, false) if port == 11434 => Place::LocalOllama,
        (true, false) => Place::LocalEndpoint,
        (false, true) => Place::OllamaCloud(Some(host)),
        (false, false) if on_own_network(&host) => Place::Network(host),
        (false, false) => Place::Remote(host),
    }
}

/// Whether something answers at a model service's address (a connection only; no model is called).
fn url_answers(url: &str) -> bool {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let hostport = rest.split('/').next().unwrap_or("");
    let with_port = if hostport.rsplit_once(':').is_some_and(|(_, p)| p.chars().all(|c| c.is_ascii_digit())) {
        hostport.to_string()
    } else if url.starts_with("https://") {
        format!("{hostport}:443")
    } else {
        format!("{hostport}:80")
    };
    use std::net::ToSocketAddrs;
    with_port.to_socket_addrs().ok().and_then(|mut a| a.next()).is_some_and(|addr| {
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(800)).is_ok()
    })
}

fn read_list(base: &Option<String>, bearer: Option<&str>) -> Result<client::SettingsList, String> {
    match base {
        None => Err("not installed".into()),
        Some(b) => match client::get_settings(b, bearer) {
            Answer::Ok(l) => Ok(l),
            _ => Err("not answering".into()),
        },
    }
}

/// The machine in a Datalake Service address (`http://machine-a:8701` -> `machine-a`).
fn host_of(address: &str) -> String {
    let a = address.split("://").last().unwrap_or(address);
    let a = a.split('/').next().unwrap_or(a);
    let host = a.rsplit_once(':').map(|(h, _)| h).unwrap_or(a);
    if host.is_empty() { "the Memory store's machine".into() } else { host.to_string() }
}

/// The settings lists the model screens read: the Datalake Service's and the Gateway Service's.
struct Lists {
    c: Config,
    secrets: Secrets,
    store_base: Option<String>,
    store: Result<client::SettingsList, String>,
    gateway_base: Option<String>,
    gateway: Result<client::SettingsList, String>,
}

impl Lists {
    fn read(home: &Home, with_gateway: bool) -> Lists {
        let c = config(home);
        let secrets = Secrets::load(home).unwrap_or_default();
        let store_base = Part::Datalake.base_url(&c);
        let store = read_list(&store_base, None);
        let gateway_base = Part::Gateway.base_url(&c);
        let gateway = if with_gateway {
            read_list(&gateway_base, bearer_for(home, &c, Part::Gateway).as_deref())
        } else {
            Err("not read".into())
        };
        Lists { c, secrets, store_base, store, gateway_base, gateway }
    }

    /// The task types the store lists (`models.<task_type>`), or the ones the menu knows when it can't be read.
    fn store_tasks(&self) -> Vec<String> {
        match &self.store {
            Ok(l) => l.settings.keys().filter_map(|k| k.strip_prefix("models.")).map(String::from).collect(),
            Err(_) => SUMMARIZER_TASKS.iter().chain(["embedder", "node_miner"].iter()).map(|t| t.to_string()).collect(),
        }
    }

    /// One row: its keys' values from their service, and whether it is on (`probe` checks the model service
    /// answers; a connection only).
    fn row(&self, label: &str, keys: Vec<String>, owner: Part, probe: bool) -> ModelRow {
        let (base, list) =
            if owner == Part::Gateway { (&self.gateway_base, &self.gateway) } else { (&self.store_base, &self.store) };
        let values: Vec<Option<Value>> = match list {
            Ok(l) => keys.iter().map(|k| l.settings.get(k).map(|s| s.value.clone()).filter(|v| !v.is_null())).collect(),
            Err(_) => vec![None; keys.len()],
        };
        // A slot whose tasks differ shows the first one that is set, so "Custom" never reads as off.
        let value = values.iter().flatten().next().cloned();
        let custom = values.iter().any(|v| *v != values[0]);
        let (set, rev) = match list {
            Ok(l) => (keys.iter().any(|k| l.settings.get(k).is_some_and(|s| s.set)), l.rev),
            Err(_) => (false, 0),
        };
        let mut missing_key = None;
        let state = match (list, &value) {
            (Err(e), _) => e.clone(),
            (Ok(_), None) => "not set".into(),
            (Ok(_), Some(v)) if v["kind"] == "nothing" => "not set".into(),
            (Ok(_), Some(v)) => {
                let key = v["key_env"].as_str().unwrap_or("");
                if !key.is_empty() && !key_is_set(&self.secrets, key) {
                    missing_key = Some(key.to_string());
                    "needs its key".into()
                } else if !probe || v["kind"] == "local" || v["url"].as_str().is_some_and(url_answers) {
                    "on".into()
                } else {
                    "not answering".into()
                }
            }
        };
        let elsewhere = (owner == Part::Datalake && !Part::Datalake.here(&self.c) && self.store_base.is_some())
            .then(|| host_of(&self.c.datalake.address));
        ModelRow {
            label: label.into(),
            keys,
            owner,
            value,
            set,
            custom,
            state,
            missing_key,
            base: base.clone(),
            rev,
            elsewhere,
            uses: String::new(),
        }
    }

    /// What the store's state means for the screens: nothing to read, or nothing answering.
    fn store_note(&self) -> Vec<String> {
        if self.store_base.is_none() {
            vec![
                "The Memory store isn't installed, so your memory has no model settings yet.".into(),
                "Install it from the main menu: Install.".into(),
            ]
        } else if self.store.is_err() {
            vec![format!(
                "The Memory store at {} does not answer: its model services cannot be read or changed.",
                Part::Datalake.shown_address(&self.c)
            )]
        } else {
            vec![]
        }
    }
}

/// The two slots: the Summarizer (the store's writing tasks) and the Embedder; a note; the status line.
fn slot_rows(home: &Home, probe: bool) -> (Vec<ModelRow>, Vec<String>, String) {
    let lists = Lists::read(home, false);
    let tasks = lists.store_tasks();
    let mut writing: Vec<String> =
        SUMMARIZER_TASKS.iter().filter(|t| tasks.iter().any(|x| x == *t)).map(|t| format!("models.{t}")).collect();
    if writing.is_empty() {
        writing = SUMMARIZER_TASKS.iter().map(|t| format!("models.{t}")).collect();
    }
    let rows = vec![
        lists.row("Summarizer", writing, Part::Datalake, probe),
        lists.row("Embedder", vec!["models.embedder".into()], Part::Datalake, probe),
    ];
    let mut note = lists.store_note();
    for k in rows.iter().filter_map(|r| r.missing_key.clone()) {
        note.push(format!("The key named {k} has no value on this machine yet: set it in Settings › Keys."));
    }
    let saving = if lists.store_base.is_none() {
        "off, no Memory store installed"
    } else if lists.store.is_err() {
        "the Memory store does not answer"
    } else {
        "on"
    };
    let word = |r: &ModelRow| match r.state.as_str() {
        "on" => "on",
        "needs its key" => "needs its key",
        "not answering" if r.place().is_some() => "not answering",
        _ => "off",
    };
    let status = format!("Saving your chats: {saving}.   Summaries: {}.   Search: {}.", word(&rows[0]), word(&rows[1]));
    (rows, note, status)
}

/// Under Advanced: each of the store's tasks but the embedder (its own slot), then the Editor's dictation.
fn task_rows(home: &Home, probe: bool) -> (Vec<ModelRow>, Vec<String>) {
    let lists = Lists::read(home, true);
    let tasks = lists.store_tasks();
    let mut rows = Vec::new();
    for (t, label) in TASK_NAMES {
        if tasks.iter().any(|x| x == t) {
            rows.push(lists.row(label, vec![format!("models.{t}")], Part::Datalake, probe));
        }
    }
    for t in tasks.iter().filter(|t| *t != "embedder" && !TASK_NAMES.iter().any(|(n, _)| n == t)) {
        let mut label = t.replace('_', " ");
        if let Some(f) = label.get_mut(0..1) {
            f.make_ascii_uppercase();
        }
        rows.push(lists.row(&label, vec![format!("models.{t}")], Part::Datalake, probe));
    }
    let writing: Vec<&ModelRow> = rows.iter().filter(|r| SUMMARIZER_TASKS.iter().any(|t| r.keys[0] == format!("models.{t}"))).collect();
    let together = writing.windows(2).all(|w| w[0].value == w[1].value);
    for r in rows.iter_mut() {
        let task = r.keys[0].trim_start_matches("models.").to_string();
        let own = r.place().map(|p| format!("{} · {}", short_url(&r.field("url")), p.short()));
        r.uses = if SUMMARIZER_TASKS.contains(&task.as_str()) && together {
            "Summarizer".into()
        } else if let Some(own) = own {
            own
        } else if task == "node_miner" {
            "off · optional; finds people, things and links".into()
        } else {
            "off".into()
        };
    }
    let mut dictation = lists.row("Dictation", vec!["models.dictation".into()], Part::Gateway, false);
    dictation.uses = "under Model services › Dictation".into();
    rows.push(dictation);
    (rows, lists.store_note())
}

pub fn models_screen(home: &Home) -> Screen {
    let (rows, note, status) = slot_rows(home, true);
    let local = Some(localmodels::state(home)).filter(|s| *s != LocalState::Unavailable);
    Screen::Models { sel: 0, rows, note, status, local, dictation: dictation_view(home) }
}

/// The Local models row: where it runs and its state, calm when off.
fn local_row(st: LocalState) -> (&'static str, Vec<Span<'static>>) {
    match st {
        LocalState::On => ("running on this machine", vec![s("● on", GREEN), s(" · free", MUTED)]),
        LocalState::Downloaded => ("downloaded, turned off", vec![s("○ off · free", DIM)]),
        LocalState::Stopped => ("turned on, not running", vec![s("● not running", AMBER)]),
        LocalState::NoGraphics => ("graphics card not usable", vec![s("● not running", AMBER)]),
        _ => ("set up both on this machine", vec![s("○ off · free · about 3.4 GB", DIM)]),
    }
}

/// Opening the Local models row: the plan and its licences when nothing is set up, else turn off, on, delete.
fn local_screen(home: &Home, st: LocalState, rows: &[ModelRow]) -> Screen {
    match st {
        LocalState::Off | LocalState::Unavailable => {
            let plan = localmodels::plan(home).map_err(|e| format!("{e:#}"));
            let port = config(home).models.port;
            let replaces = rows
                .iter()
                .filter(|r| r.place().is_some() && !is_local_models(&r.field("url"), port))
                .map(|r| r.label.clone())
                .collect();
            Screen::LocalSetup { sel: 2, plan, replaces }
        }
        st => {
            let size = localmodels::plan(home).map(|p| p.files.iter().map(|f| f.size).sum()).unwrap_or(0);
            let why = matches!(st, LocalState::NoGraphics | LocalState::Stopped).then(localmodels::why_stopped).flatten();
            Screen::LocalManage { sel: 0, state: st, size, why }
        }
    }
}

fn licences_screen(home: &Home) -> Screen {
    let text = localmodels::licences(home).unwrap_or_else(|e| format!("The licence texts could not be read: {e:#}"));
    let mut lines = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.extend(wrap(raw.trim_end(), 78));
        }
    }
    Screen::LocalLicences { lines, top: 0, speech: false }
}

fn is_local_models(url: &str, port: u16) -> bool {
    url.starts_with(&format!("http://127.0.0.1:{port}/"))
}

fn size_words(bytes: u64) -> String {
    if bytes >= 100_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{} MB", (bytes + 500_000) / 1_000_000)
    }
}

/// The consent screen: every file, its size, licence and maker; the machine; the choices.
fn local_setup_lines(l: &mut Vec<Line<'static>>, sel: usize, plan: &Result<localmodels::Plan, String>, replaces: &[String]) {
    let p = match plan {
        Ok(p) => p,
        Err(e) => {
            for w in wrap(&format!("Pioneer Model Manager could not make its plan: {e}"), 78) {
                l.push(plain(w));
            }
            l.push(blank());
            l.push(item(sel == 0, "Read the licences", 0, vec![]));
            l.push(item(sel != 0, "Back", 0, vec![]));
            return;
        }
    };
    l.push(plain("Pioneer can download and run two free AI models on this machine:"));
    let gpu = p.device.is_some();
    for f in &p.files {
        let (label, name) = match f.kind.as_str() {
            "chat" => ("Summarizer", f.name.clone()),
            "embeddings" => ("Embedder", f.name.clone()),
            _ => ("Model runner", if gpu { "GPU runner (llama.cpp)".into() } else { "CPU runner (llama.cpp)".into() }),
        };
        let maker = if f.kind == "runner" {
            "ggml authors".to_string()
        } else if f.prepared_by.is_empty() {
            f.maker.clone()
        } else {
            format!("{} ({})", f.maker, f.prepared_by)
        };
        l.push(plain(format!("  {}{}{:>7}  {}{}", pad(label, 14), pad(&name, 23), size_words(f.size), pad(&f.licence, 12), maker)));
    }
    l.push(plain("Models come from Hugging Face; the runner from llama.cpp's own releases."));
    l.push(blank());
    match &p.device {
        Some(d) => {
            l.push(plain(format!("Graphics card: {} ({} GB)", d.name, d.mib / 1024)));
            l.push(plain("Memory used: about 6.0 GiB in our 12 GB card tests (8 GB cards untested)."));
        }
        None => l.push(plain("No graphics card found — models run on your CPU (summaries will be slow).")),
    }
    let free = p.free_bytes.map(|f| format!("Free disk space: {} · ", size_words(f))).unwrap_or_default();
    l.push(plain(format!("{free}Every download is verified before it runs.")));
    if !replaces.is_empty() {
        l.push(blank());
        for w in wrap(&format!("This replaces what {} use now; search is rebuilt with the new embedder, and your chats are kept.", replaces.join(" and ")), 78) {
            l.push(plain(w));
        }
    }
    for n in &p.needs {
        l.push(blank());
        for w in wrap(&format!("This machine needs {} first: {}. Add it, then come back:", n.library, n.what), 78) {
            l.push(Line::from(vec![s(w, AMBER)]));
        }
        for h in &n.how {
            l.push(plain(format!("  {h}")));
        }
    }
    if p.needs.is_empty() && !p.ready {
        l.push(blank());
        l.push(Line::from(vec![s(format!("There is not enough free disk space for {}.", size_words(p.download_bytes)), AMBER)]));
    }
    l.push(blank());
    l.push(item(sel == 0, "Read the licences", 0, vec![]));
    if p.ready {
        l.push(item(sel == 1, &format!("I accept these licences: download (~{}) and turn on", size_words(p.download_bytes)), 0, vec![]));
        l.push(item(sel == 2, "No, go back", 0, vec![]));
    } else {
        l.push(item(sel != 0, "Back", 0, vec![]));
    }
    l.push(blank());
    l.push(hint("↑↓ move · enter choose · esc back"));
}

/// After the local models start: both slots point at them, saved the approved way (the store checks each).
pub fn fill_local_slots(home: &Home) -> Vec<actions::Step> {
    let Ok(plan) = localmodels::plan(home) else { return vec![actions::Step::bad("Reading the local models' plan", "")] };
    let port = config(home).models.port;
    let (mut rows, _, _) = slot_rows(home, false);
    let mut steps = Vec::new();
    for row in rows.iter_mut() {
        let (kind, path) = if row.is_embedder() { ("embeddings", "embeddings") } else { ("chat", "chat/completions") };
        let Some(f) = plan.model_for(kind) else { continue };
        let url = format!("http://127.0.0.1:{port}/v1/{path}");
        let (ok, msg) = save_model(home, row, &url, &f.id, localmodels::KEY);
        steps.push(if ok { actions::Step::ok(format!("{}: {}", row.label, f.name), msg) } else { actions::Step::bad(format!("Setting {}", row.label), msg) });
    }
    steps
}

/// After the local models stop: slots that point at them are emptied, so the memory says "not set", not "not answering".
pub fn empty_local_slots(home: &Home) -> Vec<actions::Step> {
    let port = config(home).models.port;
    let (mut rows, _, _) = slot_rows(home, false);
    let mut steps = Vec::new();
    for row in rows.iter_mut().filter(|r| is_local_models(&r.field("url"), port)) {
        let (ok, msg) = reset_model(home, row);
        steps.push(if ok { actions::Step::ok(format!("{}: not set", row.label), "") } else { actions::Step::bad(format!("Emptying {}", row.label), msg) });
    }
    steps
}

// -------------------------------------------------------------------- dictation

/// The measured figures the screens give for Parakeet.
const PARAKEET_SIZE: &str = "660 MB";

/// What the Dictation row and screen need: the Gateway here or not, the Editor's own choice (read with the
/// Gateway's key; the menu never writes it), `[dictation]`, and whether Parakeet can run here.
pub fn dictation_view(home: &Home) -> DictationView {
    let c = config(home);
    let here = Part::Gateway.here(&c);
    let in_editor = here
        && Part::Gateway.base_url(&c).is_some_and(|base| {
            matches!(client::get_settings(&base, bearer_for(home, &c, Part::Gateway).as_deref()),
                     Answer::Ok(l) if l.settings.get("models.dictation").is_some_and(|s| s.set))
        });
    let secrets = Secrets::load(home).unwrap_or_default();
    let missing_key = c
        .dictation
        .as_ref()
        .filter(|d| d.kind == "service")
        .and_then(|d| d.key_env.clone())
        .filter(|k| !k.is_empty() && !key_is_set(&secrets, k));
    DictationView {
        here,
        in_editor,
        now: c.dictation.clone(),
        local: dictation::available(home),
        on_disk: dictation::on_disk(home),
        missing_key,
        port: c.gateway.port,
    }
}

fn dictation_screen(home: &Home) -> Screen {
    Screen::Dictation { sel: 0, view: dictation_view(home), msg: None, busy: None }
}

fn is_local(d: &Dictation) -> bool {
    d.kind == "local"
}

/// The service's machine, from `[dictation]`'s address.
fn speech_host(d: &Dictation) -> String {
    url_host_port(d.url.as_deref().unwrap_or("")).0
}

/// The Dictation row on Model services: where the speech goes, and its state.
fn dictation_row(v: &DictationView) -> (String, Vec<Span<'static>>) {
    if !v.here {
        return ("—".into(), vec![s("the Editor isn't installed here", DIM)]);
    }
    if v.in_editor {
        return ("—".into(), vec![s("set in the Editor", MUTED)]);
    }
    match &v.now {
        None => ("—".into(), vec![s("○ off · adds voice dictation", DIM)]),
        Some(d) if is_local(d) => ("on this machine".into(), vec![s("● on", GREEN), s(" · Parakeet", MUTED)]),
        Some(d) => match &v.missing_key {
            Some(k) => (speech_host(d), vec![s("● needs its key", AMBER), s(format!(" · {k}"), MUTED)]),
            None => {
                let leaves = place_of(d.url.as_deref().unwrap_or(""), "").leaves();
                (speech_host(d), vec![s("● on", GREEN), s(" · your service", if leaves { AMBER } else { MUTED })])
            }
        },
    }
}

/// The choices: none but Back while the Editor's own choice holds; Parakeet only where the Model Manager is.
fn dictation_choices(v: &DictationView) -> Vec<DictationChoice> {
    if v.in_editor {
        return vec![DictationChoice::Back];
    }
    let mut c = Vec::new();
    if v.local {
        c.push(DictationChoice::Local);
    }
    c.push(DictationChoice::Service);
    if v.now.is_some() {
        c.push(DictationChoice::Off);
        if v.local && v.on_disk {
            c.push(DictationChoice::OffAndDelete);
        }
    }
    c.push(DictationChoice::Back);
    c
}

/// The Dictation screen: what it is, what it uses now, the choices, the microphone's rule.
fn dictation_lines(l: &mut Vec<Line<'static>>, sel: usize, v: &DictationView, msg: &Option<(bool, String)>, busy: Option<bool>) {
    l.push(plain("Dictation types what you say in the Editor (Ctrl+Space, or click the mic)."));
    let now = if v.in_editor {
        "set in the Editor (Settings › Dictation); that choice takes priority.".to_string()
    } else {
        match &v.now {
            None => "off.".into(),
            Some(d) if is_local(d) => "on, Parakeet on this machine.".into(),
            Some(d) => format!("on, your speech service at {}.", speech_host(d)),
        }
    };
    l.push(Line::from(vec![s("Now: ", MUTED), s(now, FG)]));
    if v.in_editor {
        l.push(plain("Change it in the Editor, or clear it there to use this menu instead."));
    }
    if let Some(k) = &v.missing_key {
        l.push(Line::from(s(format!("{k} has no value here yet: set it in Settings › Keys."), AMBER)));
    }
    if !v.local && !v.in_editor {
        l.push(plain("Local Parakeet uses Model Manager, which installs with the Memory store."));
    }
    l.push(blank());
    for (i, ch) in dictation_choices(v).iter().enumerate() {
        let in_use = |yes: bool| if yes { vec![s("in use", GREEN)] } else { vec![] };
        let line = match ch {
            DictationChoice::Local => {
                let using = v.now.as_ref().is_some_and(is_local);
                let rest = if using {
                    in_use(true)
                } else if v.on_disk {
                    vec![s("free · already downloaded", MUTED)]
                } else {
                    vec![s(format!("free · about {PARAKEET_SIZE} to download"), MUTED)]
                };
                item(sel == i, "Run it on this machine (Parakeet)", 35, rest)
            }
            DictationChoice::Service => {
                item(sel == i, "Use your own speech service", 35, in_use(v.now.as_ref().is_some_and(|d| !is_local(d))))
            }
            DictationChoice::Off => item(sel == i, "Turn off", 0, vec![]),
            DictationChoice::OffAndDelete => item(sel == i, &format!("Turn off and delete the model ({PARAKEET_SIZE})"), 0, vec![]),
            DictationChoice::Back => item(sel == i, "Back", 0, vec![]),
        };
        l.push(line);
    }
    if let Some(delete) = busy {
        l.push(blank());
        let what = if delete { "Turning dictation off, deleting the model" } else { "Turning dictation off" };
        l.push(Line::from(vec![b("  … ", BLUE), s(format!("{what} and restarting the Editor…"), FG)]));
    }
    l.extend(msg_line(msg));
    l.push(blank());
    l.push(plain(format!("The microphone works at http://127.0.0.1:{}; elsewhere it needs https.", v.port)));
    l.push(dim("A change briefly restarts the Editor; replies in progress stop."));
    l.push(blank());
    l.push(hint("↑↓ move · enter choose · esc back"));
}

/// Where the files come from, in words.
fn source_words(host: &str) -> String {
    if host == "huggingface.co" { "Hugging Face".into() } else { host.to_string() }
}

/// The consent screen: every file, its size, license and maker; the space; the memory it takes; the choices,
/// the cursor starting on No.
fn dictation_setup_lines(l: &mut Vec<Line<'static>>, sel: usize, plan: &Result<dictation::Plan, String>) {
    let p = match plan {
        Ok(p) => p,
        Err(e) => {
            for w in wrap(&format!("Pioneer Model Manager could not make its speech plan: {e}"), 72) {
                l.push(plain(w));
            }
            l.push(blank());
            l.push(item(sel == 0, "Read the license", 0, vec![]));
            l.push(item(sel != 0, "Back", 0, vec![]));
            l.push(blank());
            l.push(hint("↑↓ move · enter choose · esc back"));
            return;
        }
    };
    l.push(plain("Pioneer can download Parakeet and run it on this machine, free:"));
    l.push(dim(format!("  {}{:>7}  {}{}", pad("File", 30), "Size", pad("License", 11), "By")));
    let mut sources: Vec<String> = Vec::new();
    for m in &p.models {
        let by = if m.prepared_by.is_empty() { m.maker.clone() } else { format!("{} ({})", m.maker, m.prepared_by) };
        for f in &m.files {
            l.push(plain(format!("  {}{:>7}  {}{}", pad(&f.file, 30), localmodels::size_words(f.size), pad(&m.licence, 11), by)));
            if !sources.contains(&source_words(&f.source)) {
                sources.push(source_words(&f.source));
            }
        }
    }
    let total = localmodels::size_words(p.total_bytes());
    let fetch = if p.download_bytes == 0 {
        ", all here and checked".to_string()
    } else if p.download_bytes == p.total_bytes() {
        " to download".to_string()
    } else {
        format!(", {} to download", localmodels::size_words(p.download_bytes))
    };
    let free = p.free_bytes.map(|f| format!(" · Free disk space: {}", localmodels::size_words(f))).unwrap_or_default();
    l.push(plain(format!("  Total {total}{fetch}{free}")));
    for m in &p.models {
        let by = if m.prepared_by.is_empty() { m.maker.clone() } else { format!("{}; ONNX conversion by {}", m.maker, m.prepared_by) };
        l.push(plain(format!("{} by {by}.", m.name)));
    }
    l.push(plain("It knows 25 languages; no system packages needed."));
    l.push(plain("RAM used: about 1.4 GB while dictating, about 85 MB after 30 minutes"));
    l.push(plain("idle; the first dictation after that takes about a second."));
    l.push(plain(format!("Files come from {}; each is checked before it is kept.", sources.join(" and "))));
    l.push(plain("Nothing is downloaded until you accept."));
    if !p.ready {
        l.push(blank());
        l.push(Line::from(s(format!("There is not enough free disk space for {}.", localmodels::size_words(p.download_bytes)), AMBER)));
    }
    l.push(blank());
    l.push(item(sel == 0, "Read the license", 0, vec![]));
    if p.ready {
        let accept = if p.download_bytes == 0 {
            "I accept this license and turn on (already downloaded)".to_string()
        } else {
            format!("I accept this license: download (~{}) and turn on", localmodels::size_words(p.download_bytes))
        };
        l.push(item(sel == 1, &accept, 0, vec![]));
        l.push(item(sel == 2, "No, go back", 0, vec![]));
    } else {
        l.push(item(sel != 0, "Back", 0, vec![]));
    }
    l.push(blank());
    l.push(hint("↑↓ move · enter choose · esc back"));
}

fn speech_licence_screen(home: &Home) -> Screen {
    let text = dictation::licence(home).unwrap_or_else(|e| format!("The license text could not be read: {e:#}"));
    let mut lines = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.extend(wrap(raw.trim_end(), 74));
        }
    }
    Screen::LocalLicences { lines, top: 0, speech: true }
}

/// The service boxes, filled with the service in use, else the key name offered for one.
fn dictation_service_screen(v: &DictationView) -> Screen {
    let (url, model, key) = match v.now.as_ref().filter(|d| !is_local(d)) {
        Some(d) => (d.url.clone().unwrap_or_default(), d.model.clone().unwrap_or_default(), d.key_env.clone().unwrap_or_default()),
        None => (String::new(), String::new(), dictation::KEY.to_string()),
    };
    Screen::DictationService { url, model, key, focus: 0, msg: None, ok_leaves: false, checking: false }
}

/// A speech service's boxes, as the Gateway Service needs them: an http(s) address, a model, and a key name that
/// follows the model services' rule, or none.
pub fn dictation_fields_ok(url: &str, model: &str, key: &str) -> Result<(), String> {
    fields_ok(url, model, key)
}

/// A service off this machine and the person's network: the lines that ask before the speech goes there. None
/// for the service already saved, or one that stays here.
fn speech_leaves(c: &Config, url: &str, model: &str) -> Option<Vec<String>> {
    let (url, model) = (url.trim(), model.trim());
    let saved = c.dictation.as_ref().is_some_and(|d| d.url.as_deref() == Some(url) && d.model.as_deref() == Some(model));
    let Place::Remote(host) = place_of(url, "") else { return None };
    if saved {
        return None;
    }
    let mut lines = wrap(&format!("This sends your speech to {host} each time you dictate."), 72);
    lines.push("Its provider may bill you for each call.".into());
    Some(lines)
}

/// Saves the speech service and restarts the Gateway Service, in a person's words.
fn save_dictation_service(home: &Home, url: &str, model: &str, key: &str) -> (bool, String) {
    if let Err(why) = dictation_fields_ok(url, model, key) {
        return (false, why);
    }
    let (url, model, key) = (url.trim(), model.trim(), key.trim());
    let saved = report_words(dictation::turn_on_service(home, url, model, key), "Saved; the Editor restarted and is ready.");
    let secrets = Secrets::load(home).unwrap_or_default();
    if saved.0 && !key.is_empty() && !key_is_set(&secrets, key) {
        return (false, format!("Saved, but {key} has no value yet: set it in Settings › Keys."));
    }
    saved
}

/// A report as one line: its failure, or the first step that went wrong, or `done`.
fn report_words(r: anyhow::Result<Report>, done: &str) -> (bool, String) {
    match r {
        Err(e) => (false, format!("{e:#}")),
        Ok(r) => match r.failed.or_else(|| r.steps.iter().find(|s| s.ok == Some(false)).map(|s| format!("{}: {}", s.label, s.detail))) {
            Some(why) => (false, why),
            None => (true, done.into()),
        },
    }
}

fn advanced_screen(home: &Home) -> Screen {
    let (rows, note) = task_rows(home, true);
    Screen::Advanced { sel: 0, rows, note }
}

/// The screen under Model services that is now on top, read again (after an edit screen closes).
fn refresh_models(stack: &mut [Screen], home: &Home) {
    match stack.last_mut() {
        Some(top @ Screen::Models { .. }) => {
            let Screen::Models { sel: keep, .. } = *top else { return };
            *top = models_screen(home);
            if let Screen::Models { sel, .. } = top {
                *sel = keep;
            }
        }
        Some(top @ Screen::Advanced { .. }) => {
            let Screen::Advanced { sel: keep, .. } = *top else { return };
            *top = advanced_screen(home);
            if let Screen::Advanced { sel, .. } = top {
                *sel = keep;
            }
        }
        _ => {}
    }
}

/// A row's state on the main screen: calm when nothing is set, where it runs when it is on.
fn slot_state(r: &ModelRow) -> Vec<Span<'static>> {
    let what = if r.is_embedder() { "adds search" } else { "adds summaries" };
    match (r.state.as_str(), r.place()) {
        ("not set", _) => vec![s(format!("○ not set · {what}"), DIM)],
        ("on", Some(p)) => vec![s("● on", GREEN), s(format!(" · {}", p.short()), if p.leaves() { AMBER } else { MUTED })],
        ("on", None) => vec![s("● on", GREEN)],
        ("needs its key", _) => vec![s("● needs its key", AMBER), s(format!(" · {}", r.missing_key.clone().unwrap_or_default()), MUTED)],
        ("not answering", Some(p)) => vec![s("● not answering", AMBER), s(format!(" · {}", p.short()), MUTED)],
        (other, _) => vec![dot(other)],
    }
}

/// What a slot is for, above its boxes.
fn slot_intro(row: &ModelRow) -> Vec<String> {
    if row.is_embedder() {
        vec![
            "The embedder turns your saved chats into search. Any OpenAI-compatible".into(),
            "service works: one on this machine, or a cloud one.".into(),
        ]
    } else if row.label == "Summarizer" {
        vec![
            "The summarizer writes summaries, write-ups and titles for your saved chats.".into(),
            "Any OpenAI-compatible service works: one on this machine, or a cloud one.".into(),
        ]
    } else {
        vec![format!("{} can use its own service instead of its slot's.", row.label)]
    }
}

/// The starting point, as the README gives it.
fn starter_hint(row: &ModelRow) -> Vec<String> {
    let address = if row.is_embedder() {
        "http://127.0.0.1:11434/v1/embeddings"
    } else {
        "http://127.0.0.1:11434/v1/chat/completions"
    };
    vec![
        "A starting point:".into(),
        "  With a graphics card of 8 GB or more, run both on this machine (free)".into(),
        format!("  with Ollama, at {address}:"),
        "    Summarizer  qwen3.5:4b            about 3.3 GB to download".into(),
        "    Embedder    qwen3-embedding:0.6b  about 0.6 GB to download".into(),
        "    Together they took about 6.8 GiB of graphics memory in our tests:".into(),
        "    comfortable on 12 GB; tight on 8 GB with a screen (untested on 8 GB).".into(),
        "  Smaller card, no GPU, or prefer a cloud service: use any".into(),
        "  OpenAI-compatible service, ideally one key for both.".into(),
    ]
}

/// `Address  > value`, the label in its column.
fn field_line(label: &str, value: &str, focused: bool) -> Line<'static> {
    let mut spans = vec![s(pad(label, 9), FG)];
    spans.extend(input(value, false, focused).spans);
    Line::from(spans)
}

/// Opens a row's edit screen, or says why it is changed elsewhere.
fn open_row(row: &ModelRow) -> Result<Screen, String> {
    if row.keys.iter().any(|k| k == "models.dictation") {
        return Err("Dictation: choose it under Model services › Dictation.".into());
    }
    if row.editor_only() {
        return Err(format!("{}: change it in the Editor; it chooses where your speech is sent.", row.label));
    }
    if let Some(host) = &row.elsewhere {
        return Err(format!(
            "{}: change this on {host}, where your Memory store runs; its settings are changed only there.",
            row.label
        ));
    }
    let row = row.clone();
    let (url, model, key) = (row.field("url"), row.field("model"), row.field("key_env"));
    Ok(Screen::ModelEdit { row, url, model, key, focus: 0, msg: None, ok_billed: false, ok_rebuild: false, checking: false })
}

/// The choices under a model service's boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditChoice {
    Save,
    Off,
    Back,
}

impl EditChoice {
    fn label(self) -> &'static str {
        match self {
            EditChoice::Save => "Save",
            EditChoice::Off => "Turn it off",
            EditChoice::Back => "Back",
        }
    }
}

fn edit_choices(row: &ModelRow) -> Vec<EditChoice> {
    if row.set { vec![EditChoice::Save, EditChoice::Off, EditChoice::Back] } else { vec![EditChoice::Save, EditChoice::Back] }
}

fn fields_ok(url: &str, model: &str, key: &str) -> Result<(), String> {
    let (url, model, key) = (url.trim(), model.trim(), key.trim());
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("An address must start with http:// or https://.".into());
    }
    if model.is_empty() {
        return Err("Enter the model name used by that service.".into());
    }
    if !key.is_empty() && !secrets::model_key_name(key) {
        return Err(MODEL_KEY_RULE.into());
    }
    Ok(())
}

/// What saving asks before it writes: a billed service once (not again for the one already saved), then a new
/// embedder model's rebuild. `None`: nothing to ask, save.
fn next_save_step(row: &ModelRow, url: &str, model: &str, ok_billed: bool, ok_rebuild: bool) -> Option<Screen> {
    let (url, model) = (url.trim(), model.trim());
    let place = place_of(url, model);
    let same_as_saved = row.field("url") == url && row.field("model") == model && !row.custom;
    if place.leaves() && !ok_billed && !same_as_saved {
        return Some(Screen::ModelConfirm { label: row.label.clone(), ask: Ask::Billed(billed_lines(row, &place)), sel: 1 });
    }
    let old = row.field("model");
    if row.is_embedder() && !old.is_empty() && old != model && !ok_rebuild {
        return Some(Screen::ModelConfirm { label: row.label.clone(), ask: Ask::Rebuild, sel: 0 });
    }
    None
}

/// Where a service off this machine and network sends the chats, and who bills, in a person's words.
fn billed_lines(row: &ModelRow, place: &Place) -> Vec<String> {
    let what = if row.is_embedder() { "your saved chats and every search you type" } else { "your chats" };
    let purpose = if row.is_embedder() {
        String::new()
    } else if row.label == "Summarizer" {
        " to be summarized".into()
    } else {
        format!(" for {}", row.label.to_lowercase())
    };
    let first = match place {
        Place::OllamaCloud(None) => format!("This sends {what} through Ollama on this machine to Ollama Cloud{purpose}."),
        Place::OllamaCloud(Some(h)) => format!("This sends {what} through Ollama on {h} to Ollama Cloud{purpose}."),
        Place::Remote(h) | Place::Network(h) => format!("This sends {what} to {h}{purpose}."),
        Place::LocalOllama | Place::LocalEndpoint => format!("This sends {what} to this machine{purpose}."),
    };
    let bill = if place.billed() { "Ollama bills you for each call." } else { "Its provider may bill you for each call." };
    let mut lines = wrap(&first, 72);
    lines.push(bill.into());
    lines
}

/// Reads the row again after a stale refusal, so the next write carries the current revision.
fn reread_row(row: &mut ModelRow, bearer: Option<&str>) {
    if let Ok(l) = read_list(&row.base, bearer) {
        let values: Vec<Option<Value>> =
            row.keys.iter().map(|k| l.settings.get(k).map(|s| s.value.clone()).filter(|v| !v.is_null())).collect();
        row.value = values.iter().flatten().next().cloned();
        row.custom = values.iter().any(|v| *v != values[0]);
        row.set = row.keys.iter().any(|k| l.settings.get(k).is_some_and(|s| s.set));
        row.rev = l.rev;
    }
}

/// One write's answer in plain words; `None` when it was saved.
fn write_answer(row: &mut ModelRow, ans: Answer<Value>, bearer: Option<&str>) -> Option<String> {
    let base = row.base.clone().unwrap_or_default();
    match ans {
        Answer::Ok(a) => {
            row.rev = a["rev"].as_i64().unwrap_or(row.rev);
            None
        }
        Answer::Stale => {
            reread_row(row, bearer);
            Some(client::refusal_words(&row.owner.title(), "stale", ""))
        }
        Answer::Refused { code, message } => Some(client::refusal_words(&row.owner.title(), &code, &message)),
        Answer::NoAnswer(_) => Some(format!(
            "{} at {} does not answer; the change was not saved.",
            row.owner.title(),
            base.trim_start_matches("http://")
        )),
    }
}

fn default_protocol(key: &str) -> &'static str {
    match key {
        "models.embedder" => "embeddings",
        "models.node_miner" => "gliner2-api",
        _ => "chat",
    }
}

/// Writes the same service to each of the row's keys, one after another, each carrying the revision the last
/// answered. The Datalake Service checks a new embedder with one call before it keeps it.
fn save_model(home: &Home, row: &mut ModelRow, url: &str, model: &str, key: &str) -> (bool, String) {
    if let Err(why) = fields_ok(url, model, key) {
        return (false, why);
    }
    let (url, model, key) = (url.trim(), model.trim(), key.trim());
    if row.base.is_none() {
        return (false, format!("{} isn't installed: Install it from the main menu.", row.owner.title()));
    }
    let base = row.base.clone().unwrap_or_default();
    let c = config(home);
    let bearer = bearer_for(home, &c, row.owner);
    for k in row.keys.clone() {
        let mut v = row.value.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
        if k == "models.dictation" {
            v["kind"] = json!("service");
        } else if v.get("protocol").is_none() {
            v["protocol"] = json!(default_protocol(&k));
        }
        v["url"] = json!(url);
        v["model"] = json!(model);
        v["key_env"] = json!(key);
        let ans = client::put_setting(&base, &k, v.clone(), row.rev, bearer.as_deref());
        if let Some(why) = write_answer(row, ans, bearer.as_deref()) {
            return (false, why);
        }
        row.value = Some(v);
        row.set = true;
    }
    row.custom = false;
    if url_answers(url) {
        (true, format!("It answers. {}: on, {}.", row.label, place_of(url, model).short()))
    } else {
        (false, format!("Saved, but nothing answers at {url} yet."))
    }
}

/// Turns a row off: its keys go back to the release's default (none set).
fn reset_model(home: &Home, row: &mut ModelRow) -> (bool, String) {
    if row.base.is_none() {
        return (false, format!("{} isn't installed: Install it from the main menu.", row.owner.title()));
    }
    let base = row.base.clone().unwrap_or_default();
    let c = config(home);
    let bearer = bearer_for(home, &c, row.owner);
    for k in row.keys.clone() {
        let ans = client::delete_setting(&base, &k, row.rev, bearer.as_deref());
        if let Some(why) = write_answer(row, ans, bearer.as_deref()) {
            return (false, why);
        }
    }
    reread_row(row, bearer.as_deref());
    (true, format!("{}: off.", row.label))
}

pub fn keys_screen(home: &Home, msg: Option<(bool, String)>) -> Screen {
    let secrets = Secrets::load(home).unwrap_or_default();
    let mut names: Vec<String> = secrets.names().into_iter().filter(|n| !secrets::ours(n)).collect();
    for r in task_rows(home, false).0.into_iter().chain(slot_rows(home, false).0) {
        if let Some(k) = r.value.as_ref().and_then(|v| v["key_env"].as_str()).filter(|k| !k.is_empty()) {
            if !names.iter().any(|n| n == k) {
                names.push(k.to_string());
            }
        }
    }
    let speech_key = config(home).dictation.and_then(|d| d.key_env).filter(|k| !k.is_empty());
    if let Some(k) = speech_key.filter(|k| !names.contains(k)) {
        names.push(k);
    }
    let rows = names.into_iter().map(|n| (n.clone(), key_is_set(&secrets, &n))).collect();
    Screen::Keys { sel: 0, rows, msg }
}

fn save_key(home: &Home, name: &str, value: &str) -> (bool, String) {
    let mut secrets = match Secrets::load(home) {
        Ok(s) => s,
        Err(e) => return (false, e.to_string()),
    };
    if let Err(e) = secrets.set(name, value).and_then(|_| secrets.save(home)) {
        return (false, e.to_string());
    }
    // A value is read at start: the services on this machine that are running restart.
    let c = config(home);
    let mut restarted = Vec::new();
    for p in ALL {
        if p.here(&c) && system::unit_state(p.unit()).running() && system::systemctl(&["restart", p.unit()]).is_ok() {
            restarted.push(p.name());
        }
    }
    if restarted.is_empty() {
        (true, format!("{name} saved."))
    } else {
        (true, format!("{name} saved; restarted {} to read it.", restarted.join(", ")))
    }
}

fn port_rows(c: &Config) -> Vec<(String, PortOf)> {
    let mut rows = Vec::new();
    for p in ALL {
        if !p.here(c) {
            continue;
        }
        rows.push((p.name().to_string(), PortOf::Part(p)));
        if p == Part::Datalake {
            rows.push(("    SeaweedFS".into(), PortOf::SeaweedS3));
            rows.push(("    its catalog".into(), PortOf::SeaweedCatalog));
            rows.push(("    its admin".into(), PortOf::SeaweedAdmin));
        }
    }
    rows
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_update_screen_says_why_it_cannot_check_in_plain_words() {
        let none = plain_list_error("no version list at /home/alice/.pioneer/release.toml: No such file or directory (os error 2)");
        assert_eq!(none, "nothing is installed yet, so there is nothing to update");
        let offline = plain_list_error("https://example.com/latest.toml: io: Connection refused");
        assert!(offline.contains("internet connection"), "{offline}");
        let other = plain_list_error("the version list is not valid TOML: expected `=`");
        assert!(!other.contains("TOML") && !other.contains("os error"), "{other}");
    }
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::{Arc, Mutex};

    fn local_plan(needs: bool, ready: bool) -> localmodels::Plan {
        let f = |kind: &str, name: &str, licence: &str, size: u64| localmodels::PlanFile {
            kind: kind.into(), id: name.to_lowercase(), name: name.into(), maker: "Qwen".into(),
            prepared_by: String::new(), licence: licence.into(), file: format!("{name}.gguf"),
            source: "huggingface.co".into(), size, present: false,
        };
        localmodels::Plan {
            id: "e7ce9ddaf23b9d52".into(),
            profile: "gpu-8gb".into(),
            profile_summary: "graphics card".into(),
            device: Some(localmodels::Device { name: "NVIDIA GeForce RTX 3080".into(), mib: 12288 }),
            files: vec![f("runner", "llama.cpp", "MIT", 29_481_739), f("chat", "Qwen3.5 4B", "Apache-2.0", 2_740_937_888),
                        f("embeddings", "Qwen3 Embedding 0.6B", "Apache-2.0", 639_150_592)],
            download_bytes: 3_409_570_219,
            free_bytes: Some(412_000_000_000),
            needs: if needs {
                vec![localmodels::Need { library: "libgomp.so.1".into(), what: "GCC's OpenMP runtime".into(),
                                         how: vec!["Ubuntu, Debian: sudo apt install libgomp1".into()] }]
            } else { vec![] },
            ready,
        }
    }

    fn lines_text(lines: &[Line]) -> String {
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_local_models_consent_names_every_licence_and_starts_on_no() {
        let mut l = Vec::new();
        local_setup_lines(&mut l, 2, &Ok(local_plan(false, true)), &[]);
        let t = lines_text(&l);
        for want in ["Qwen3.5 4B", "2.7 GB", "Apache-2.0", "MIT", "29 MB", "Read the licences",
                     "I accept these licences: download (~3.4 GB) and turn on", "8 GB cards untested", "about 6.0 GiB"] {
            assert!(t.contains(want), "missing {want}:\n{t}");
        }
        let no = t.lines().find(|x| x.contains("No, go back")).unwrap();
        assert!(no.trim_start().starts_with('▸'), "the cursor starts on No: {no}");
        assert!(t.lines().all(|x| x.chars().count() <= 80), "fits 80 columns:\n{t}");
    }

    #[test]
    fn nothing_can_be_accepted_while_a_library_is_missing() {
        let mut l = Vec::new();
        local_setup_lines(&mut l, 1, &Ok(local_plan(true, false)), &[]);
        let t = lines_text(&l);
        assert!(!t.contains("I accept"), "{t}");
        assert!(t.contains("libgomp.so.1") && t.contains("sudo apt install libgomp1"), "{t}");
    }

    /// A stand-in Datalake Service on a free port: answers GET /settings with the store's list
    /// shape (one billed suggestion), refuses the first PUT as stale (409), then saves.
    fn fake_datalake(port: u16) -> Arc<Mutex<Vec<(String, String)>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            let mut puts = 0;
            for stream in listener.incoming().flatten() {
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let line = first.trim().to_string();
                log.lock().unwrap().push((line.clone(), String::from_utf8_lossy(&body).to_string()));
                let sug = r#"{"protocol":"chat","url":"http://127.0.0.1:11434/v1/chat/completions","model":"writer","key_env":"","billed":true}"#;
                let (status, answer) = if line.starts_with("GET /settings") {
                    (200, format!(
                        r#"{{"list":1,"rev":7,"settings":{{"models.narrator":{{"value":null,"default":null,"set":false,"suggestion":{sug}}},"models.titler":{{"value":null,"default":null,"set":false,"suggestion":{sug}}},"models.embedder":{{"value":null,"default":null,"set":false}},"models.reranker":{{"value":null,"default":null,"set":false}},"store.model_call_cap":{{"value":500,"default":500,"set":false}}}}}}"#
                    ))
                } else if line.starts_with("PUT ") {
                    puts += 1;
                    if puts == 1 {
                        (409, r#"{"error":"stale","message":"models.narrator changed at rev 7"}"#.to_string())
                    } else {
                        (200, format!(r#"{{"key":"k","value":{{}},"rev":{}}}"#, 7 + puts))
                    }
                } else {
                    (404, r#"{"error":"no_setting","message":"no"}"#.to_string())
                };
                let mut s = stream;
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        seen
    }

    fn home_with_datalake(port: u16) -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        let mut c = Config::default();
        c.datalake.here = true;
        c.datalake.port = port;
        c.gateway.port = 8619; // nothing listens there
        c.save(&home).unwrap();
        (dir, home)
    }

    fn text(app: &App) -> String {
        app.lines().iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    fn enter(app: &mut App) {
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }

    #[test]
    fn model_services_show_two_slots_and_a_billed_service_asks_once_before_anything_is_written() {
        let seen = fake_datalake(8611);
        let (_d, home) = home_with_datalake(8611);
        let (rows, _note, status) = slot_rows(&home, false);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Summarizer", "Embedder"]);
        // the Summarizer fills the writing tasks the store lists (here narrator and titler; no summarizer)
        assert_eq!(rows[0].keys, ["models.narrator", "models.titler"]);
        assert_eq!(rows[0].state, "not set");
        assert_eq!(status, "Saving your chats: on.   Summaries: off.   Search: off.");

        // Advanced: the store's tasks but the embedder, a task type the menu has never heard of, then dictation.
        let (tasks, note) = task_rows(&home, false);
        let labels: Vec<&str> = tasks.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Chat write-ups", "Titles", "Reranker", "Dictation"]);
        assert_eq!(tasks[0].uses, "Summarizer");
        assert_eq!(tasks[2].uses, "off");
        assert_eq!(tasks[3].uses, "under Model services › Dictation");
        let mut app = App::new(home.clone());
        app.stack.push(Screen::Advanced { sel: 3, rows: tasks, note });
        enter(&mut app);
        assert!(matches!(app.stack.last(), Some(Screen::Advanced { note, .. }) if note[0] == "Dictation: choose it under Model services › Dictation."));

        // The main screen: calm, nothing set is a working state.
        let mut app = App::new(home.clone());
        app.stack.push(models_screen(&home));
        let screen = text(&app);
        assert!(screen.contains("Your memory already saves every chat, with no model needed."), "{screen}");
        assert!(screen.contains("○ not set · adds summaries") && screen.contains("○ not set · adds search"), "{screen}");
        assert!(!screen.contains("not connected"), "{screen}");

        // A cloud service: Save asks first, the cursor on No; No writes nothing.
        enter(&mut app);
        if let Some(Screen::ModelEdit { url, model, focus, .. }) = app.stack.last_mut() {
            (*url, *model, *focus) = ("https://api.example.com/v1/chat/completions".into(), "m".into(), 3);
        }
        assert!(text(&app).contains("Remote endpoint · api.example.com"));
        enter(&mut app);
        assert!(matches!(app.stack.last(), Some(Screen::ModelConfirm { sel: 1, ask: Ask::Billed(_), .. })));
        assert!(text(&app).contains("This sends your chats to api.example.com to be summarized."), "{}", text(&app));
        enter(&mut app);
        assert!(matches!(app.stack.last(), Some(Screen::ModelEdit { checking: false, .. })));
        let puts = || seen.lock().unwrap().iter().filter(|(l, _)| l.starts_with("PUT")).cloned().collect::<Vec<_>>();
        assert!(puts().is_empty(), "No writes nothing");

        // Yes: the screen shows the wait, then the save runs. The first write comes back stale (409): nothing saved.
        enter(&mut app);
        app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        enter(&mut app);
        assert!(app.check_waiting());
        assert!(text(&app).contains("Saving…"));
        app.run_check();
        assert!(matches!(app.stack.last(), Some(Screen::ModelEdit { msg: Some((false, m)), .. }) if m.contains("nothing was saved")));
        // Again: both writing tasks get the same service, one after another, each carrying the last revision.
        enter(&mut app);
        app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        enter(&mut app);
        app.run_check();
        let puts = puts();
        assert_eq!(puts.len(), 3);
        assert!(puts[1].0.starts_with("PUT /settings/models.narrator "));
        assert!(puts[2].0.starts_with("PUT /settings/models.titler "));
        let body: Value = serde_json::from_str(&puts[1].1).unwrap();
        assert_eq!(body["by"], "menu");
        assert_eq!(body["base_rev"], 7);
        assert_eq!(body["value"]["url"], "https://api.example.com/v1/chat/completions");
        assert_eq!(body["value"]["protocol"], "chat");
        let body: Value = serde_json::from_str(&puts[2].1).unwrap();
        assert_eq!(body["base_rev"], 9, "the second write carries the rev the first answered");
        // Saved once, it is not asked again for the same service.
        enter(&mut app);
        assert!(app.check_waiting(), "the same billed service saved again asks nothing");
    }

    fn view() -> DictationView {
        DictationView { here: true, in_editor: false, now: None, local: true, on_disk: false, missing_key: None, port: 8700 }
    }

    fn spans_text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn dictation_text(v: &DictationView, sel: usize) -> String {
        let mut l = Vec::new();
        dictation_lines(&mut l, sel, v, &None, None);
        lines_text(&l)
    }

    #[test]
    fn the_dictation_row_says_where_the_speech_goes() {
        let row = |v: &DictationView| {
            let (a, st) = dictation_row(v);
            (a, spans_text(&st))
        };
        assert_eq!(row(&view()), ("—".into(), "○ off · adds voice dictation".into()));
        let local = DictationView { now: Some(Dictation::local(std::path::Path::new("/h/.pioneer/data/models/speech/p"))), ..view() };
        assert_eq!(row(&local), ("on this machine".into(), "● on · Parakeet".into()));
        let service = DictationView { now: Some(Dictation::service("https://speech.example.com/v1/audio/transcriptions", "w", "")), ..view() };
        assert_eq!(row(&service), ("speech.example.com".into(), "● on · your service".into()));
        let no_key = DictationView { missing_key: Some("MODEL_KEY_SPEECH".into()), ..service.clone() };
        assert_eq!(row(&no_key).1, "● needs its key · MODEL_KEY_SPEECH");
        let editor = DictationView { in_editor: true, ..local.clone() };
        assert_eq!(row(&editor), ("—".into(), "set in the Editor".into()));
        let elsewhere = DictationView { here: false, ..view() };
        assert_eq!(row(&elsewhere), ("—".into(), "the Editor isn't installed here".into()));

        // The Editor's own choice wins: the screen says so and offers only Back.
        assert_eq!(dictation_choices(&editor), [DictationChoice::Back]);
        let t = dictation_text(&editor, 0);
        assert!(t.contains("Now: set in the Editor") && t.contains("that choice takes priority"), "{t}");
        // Off is offered only when on; deleting only when the model is on disk.
        assert_eq!(dictation_choices(&view()), [DictationChoice::Local, DictationChoice::Service, DictationChoice::Back]);
        let on_disk = DictationView { on_disk: true, ..local.clone() };
        assert_eq!(
            dictation_choices(&on_disk),
            [DictationChoice::Local, DictationChoice::Service, DictationChoice::Off, DictationChoice::OffAndDelete, DictationChoice::Back]
        );
        let t = dictation_text(&on_disk, 0);
        for want in ["Now: on, Parakeet on this machine.", "in use", "Turn off and delete the model (660 MB)",
                     "The microphone works at http://127.0.0.1:8700; elsewhere it needs https."] {
            assert!(t.contains(want), "missing {want}:\n{t}");
        }
        assert!(t.lines().all(|x| x.chars().count() <= 74), "fits 74 columns:\n{t}");
    }

    #[test]
    fn without_the_model_manager_parakeet_is_explained_and_not_offered() {
        let v = DictationView { local: false, ..view() };
        assert_eq!(dictation_choices(&v), [DictationChoice::Service, DictationChoice::Back]);
        let t = dictation_text(&v, 0);
        assert!(!t.contains("Run it on this machine"), "{t}");
        assert!(t.contains("Local Parakeet uses Model Manager"), "{t}");
        let on = DictationView { now: Some(Dictation::service("http://127.0.0.1:9000/v1/audio/transcriptions", "m", "")), ..v };
        assert_eq!(dictation_choices(&on), [DictationChoice::Service, DictationChoice::Off, DictationChoice::Back]);
    }

    fn speech_plan(present: bool) -> dictation::Plan {
        let f = |file: &str, size: u64| dictation::PlanFile { file: file.into(), source: "huggingface.co".into(), size, present };
        dictation::Plan {
            id: "5eec4c0ffee00001".into(),
            models: vec![dictation::PlanModel {
                id: "parakeet-tdt-0.6b-v3".into(),
                name: "Parakeet TDT 0.6B v3".into(),
                maker: "NVIDIA".into(),
                prepared_by: "istupakov".into(),
                licence: "CC-BY-4.0".into(),
                path: "/h/.pioneer/data/models/speech/parakeet-tdt-0.6b-v3".into(),
                files: vec![f("encoder-model.int8.onnx", 636_386_400), f("decoder_joint-model.int8.onnx", 23_543_873), f("vocab.txt", 93_939)],
            }],
            download_bytes: if present { 0 } else { 660_024_212 },
            free_bytes: Some(412_000_000_000),
            ready: true,
        }
    }

    #[test]
    fn the_dictation_consent_names_the_license_and_the_memory_and_starts_on_no() {
        let (_d, home) = home_with_datalake(8613);
        let mut app = App::new(home.clone());
        app.stack.push(Screen::DictationSetup { sel: 2, plan: Ok(speech_plan(false)) });
        let t = text(&app);
        for want in ["encoder-model.int8.onnx", "636 MB", "CC-BY-4.0", "NVIDIA (istupakov)", "Total 660 MB to download",
                     "about 1.4 GB while dictating", "about 85 MB after 30 minutes", "Nothing is downloaded until you accept.",
                     "I accept this license: download (~660 MB) and turn on"] {
            assert!(t.contains(want), "missing {want}:\n{t}");
        }
        let no = t.lines().find(|x| x.contains("No, go back")).unwrap();
        assert!(no.trim_start().starts_with('▸'), "the cursor starts on No: {no}");
        assert!(t.lines().all(|x| x.chars().count() <= 74), "fits 74 columns:\n{t}");
        // Enter on No goes back and starts nothing.
        enter(&mut app);
        assert!(app.job.is_none() && !matches!(app.stack.last(), Some(Screen::DictationSetup { .. })));
        // Everything here already: nothing to download, the acceptance is still asked.
        app.stack.push(Screen::DictationSetup { sel: 1, plan: Ok(speech_plan(true)) });
        assert!(text(&app).contains("I accept this license and turn on (already downloaded)"));
        enter(&mut app);
        assert!(matches!(&app.job, Some(Job::DictationLocal { accept }) if accept == "5eec4c0ffee00001"));
        assert!(Config::load(&home).unwrap().dictation.is_none(), "accepting hands the job over; the screen writes nothing");
    }

    #[test]
    fn a_speech_service_with_a_bad_address_or_key_name_is_refused_and_nothing_is_written() {
        let (_d, home) = home_with_datalake(8614);
        let mut app = App::new(home.clone());
        let save = |app: &mut App, url: &str, key: &str| {
            app.stack.push(Screen::DictationService {
                url: url.into(), model: "whisper-1".into(), key: key.into(), focus: 3, msg: None, ok_leaves: false, checking: false,
            });
            enter(app);
            let Some(Screen::DictationService { msg, checking, .. }) = app.stack.pop() else { panic!("stays on the screen") };
            assert!(!checking, "no save runs");
            msg
        };
        let m = save(&mut app, "ftp://speech.example.com/v1/audio/transcriptions", "");
        assert!(matches!(&m, Some((false, w)) if w.contains("http:// or https://")), "{m:?}");
        let m = save(&mut app, "http://127.0.0.1:9000/v1/audio/transcriptions", "OPENAI_API_KEY");
        assert!(matches!(&m, Some((false, w)) if w == MODEL_KEY_RULE), "{m:?}");
        assert!(!std::fs::read_to_string(home.config()).unwrap().contains("[dictation]"));
        // A remote service asks first, the cursor on No; No writes nothing.
        app.stack.push(Screen::DictationService {
            url: "https://speech.example.com/v1/audio/transcriptions".into(), model: "whisper-1".into(),
            key: dictation::KEY.into(), focus: 3, msg: None, ok_leaves: false, checking: false,
        });
        enter(&mut app);
        assert!(matches!(app.stack.last(), Some(Screen::ModelConfirm { sel: 1, ask: Ask::Speech(_), .. })));
        assert!(text(&app).contains("This sends your speech to speech.example.com each time you dictate."), "{}", text(&app));
        enter(&mut app);
        assert!(matches!(app.stack.last(), Some(Screen::DictationService { checking: false, .. })));
        assert!(!app.check_waiting());
        assert!(!std::fs::read_to_string(home.config()).unwrap().contains("[dictation]"));
        // Yes: the save waits for the screen to show it (not run here: it restarts the Gateway Service).
        enter(&mut app);
        app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        enter(&mut app);
        assert!(app.check_waiting());
    }

    #[test]
    fn model_services_lists_dictation_between_the_embedder_and_advanced() {
        let (_d, home) = home_with_datalake(8615);
        let mut app = App::new(home.clone());
        app.stack.push(models_screen(&home));
        let t = text(&app);
        let order: Vec<usize> = ["Embedder", "Dictation", "Advanced", "Back"].iter().map(|w| t.find(&format!("  {w}")).unwrap()).collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{t}");
        // No Gateway Service on this machine: the row says so, and choosing it explains.
        assert!(t.lines().any(|x| x.contains("Dictation") && x.contains("the Editor isn't installed here")), "{t}");
        for _ in 0..2 {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        enter(&mut app);
        assert!(matches!(app.stack.last(), Some(Screen::Models { note, .. }) if note[0].starts_with("Dictation: the Editor isn't installed here")));
    }

    #[test]
    fn the_place_is_read_strictly_from_the_address_and_the_model() {
        let p = |u: &str, m: &str| place_of(u, m);
        // this machine: exactly localhost or a loopback address; Ollama by its own port
        assert_eq!(p("http://127.0.0.1:11434/v1/chat/completions", "qwen3.5:4b"), Place::LocalOllama);
        assert_eq!(p("http://[::1]:11434/v1/embeddings", "qwen3-embedding:0.6b"), Place::LocalOllama);
        assert_eq!(p("http://localhost:11434/v1/embeddings", "e"), Place::LocalOllama);
        assert_eq!(p("http://127.0.0.2:11434/v1/embeddings", "e"), Place::LocalOllama);
        // a local relay: on this machine, never called free, and saving it asks nothing
        assert_eq!(p("http://127.0.0.1:4000/v1/chat/completions", "gpt-4o"), Place::LocalEndpoint);
        assert!(!Place::LocalEndpoint.leaves() && !Place::LocalEndpoint.label().contains("free"));
        // names that only look local are not
        assert_eq!(p("http://127.example.com:11434/v1/embeddings", "e"), Place::Remote("127.example.com".into()));
        assert_eq!(p("http://localhost.example.com/v1/embeddings", "e"), Place::Remote("localhost.example.com".into()));
        assert_eq!(p("http://0.0.0.0:11434/v1/embeddings", "e"), Place::Remote("0.0.0.0".into()));
        // Ollama Cloud takes priority, wherever the Ollama is
        assert_eq!(p("http://127.0.0.1:11434/v1/chat/completions", "deepseek-v4.1-flash:cloud"), Place::OllamaCloud(None));
        assert_eq!(p("http://localhost:11434/v1/chat/completions", "gpt-oss:120b-cloud"), Place::OllamaCloud(None));
        assert_eq!(p("http://gpu-box:11434/v1/chat/completions", "x:cloud"), Place::OllamaCloud(Some("gpu-box".into())));
        assert!(p("http://127.0.0.1:11434/v1/chat/completions", "a:CLOUD").billed());
        // the person's own network
        assert_eq!(p("http://192.168.1.20:11434/v1/embeddings", "e"), Place::Network("192.168.1.20".into()));
        assert_eq!(p("http://gpu-box:11434/v1/embeddings", "e"), Place::Network("gpu-box".into()));
        assert_eq!(p("http://100.100.1.2:11434/v1/embeddings", "e"), Place::Network("100.100.1.2".into()));
        // anything else is remote: a self-hosted domain is not called billed, and saving it still asks
        let own = p("https://llm.example.org/v1/chat/completions", "m");
        assert_eq!(own, Place::Remote("llm.example.org".into()));
        assert!(own.leaves() && !own.billed());
        assert_eq!(p("http://8.8.8.8/v1/embeddings", "e"), Place::Remote("8.8.8.8".into()));
        assert_eq!(p("https://api.example.com/v1/embeddings", "e").label(), "Remote endpoint · api.example.com · its provider may bill you");
        assert_eq!(
            p("http://127.0.0.1:11434/v1/chat/completions", "a:cloud").label(),
            "Ollama Cloud · billed · through Ollama on this machine"
        );
    }

    #[test]
    fn the_embedder_asks_before_a_new_model_rebuilds_search_and_where_a_billed_one_sends() {
        let mut row = ModelRow {
            label: "Embedder".into(),
            keys: vec!["models.embedder".into()],
            owner: Part::Datalake,
            value: Some(json!({"url": "http://127.0.0.1:11434/v1/embeddings", "model": "a"})),
            set: true,
            custom: false,
            state: "on".into(),
            missing_key: None,
            base: None,
            rev: 0,
            elsewhere: None,
            uses: String::new(),
        };
        let url = "http://127.0.0.1:11434/v1/embeddings";
        assert!(matches!(next_save_step(&row, url, "b", false, false), Some(Screen::ModelConfirm { ask: Ask::Rebuild, sel: 0, .. })));
        assert!(next_save_step(&row, url, "b", false, true).is_none());
        // the same model at another place rebuilds nothing, and asks nothing
        assert!(next_save_step(&row, "http://10.0.0.5:11434/v1/embeddings", "a", false, false).is_none());
        // a billed one says the searches go too, and through Ollama, never "to 127.0.0.1"
        let Some(Screen::ModelConfirm { ask: Ask::Billed(lines), .. }) = next_save_step(&row, url, "e:cloud", false, false) else {
            panic!("a :cloud model asks first")
        };
        let said = lines.join(" ");
        assert!(said.contains("your saved chats and every search you type through Ollama on this machine to Ollama Cloud"), "{said}");
        assert!(!said.contains("127.0.0.1"));
        // nothing set: no model to compare, no rebuild asked
        row.value = None;
        assert!(next_save_step(&row, url, "b", false, false).is_none());
    }

    #[test]
    fn with_no_memory_store_anywhere_the_slots_say_not_installed_and_name_no_machine() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path());
        Config::default().save(&home).unwrap();
        let (rows, note, status) = slot_rows(&home, false);
        assert!(rows.iter().all(|r| r.state == "not installed" && r.elsewhere.is_none()), "{rows:?}");
        assert!(note[0].contains("isn't installed"), "{note:?}");
        assert!(status.starts_with("Saving your chats: off, no Memory store installed."), "{status}");
    }

    #[test]
    fn a_summarizer_whose_tasks_differ_reads_custom_and_shows_the_one_that_is_set() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Config::default();
        c.datalake.here = true;
        let set = |v: Value| client::Setting { value: v, default: Value::Null, set: true, suggestion: None };
        let unset = client::Setting { value: Value::Null, default: Value::Null, set: false, suggestion: None };
        let local = json!({"url": "http://127.0.0.1:11434/v1/chat/completions", "model": "qwen3.5:4b", "key_env": ""});
        let settings = [("models.narrator", unset.clone()), ("models.summarizer", set(local)), ("models.titler", unset)]
            .into_iter()
            .map(|(k, s)| (k.to_string(), s))
            .collect();
        let lists = Lists {
            c,
            secrets: Secrets::load(&Home::at(dir.path())).unwrap_or_default(),
            store_base: Some("http://127.0.0.1:1".into()),
            store: Ok(client::SettingsList { list: 1, rev: 4, settings }),
            gateway_base: None,
            gateway: Err("not read".into()),
        };
        let keys = SUMMARIZER_TASKS.iter().map(|t| format!("models.{t}")).collect();
        let row = lists.row("Summarizer", keys, Part::Datalake, false);
        assert!(row.custom);
        assert_eq!(row.state, "on");
        assert_eq!(row.place(), Some(Place::LocalOllama));
    }

    #[test]
    fn a_datalake_elsewhere_is_named_by_its_machine() {
        assert_eq!(host_of("http://machine-a:8701"), "machine-a");
        assert_eq!(host_of("machine-a:8701"), "machine-a");
        assert_eq!(host_of("http://10.0.0.2:8701/"), "10.0.0.2");
        assert_eq!(host_of(""), "the Memory store's machine");
    }

    #[test]
    fn a_model_services_key_must_be_named_model_key() {
        let (_d, home) = home_with_datalake(8612);
        let mut row = ModelRow {
            label: "Chat write-ups".into(),
            keys: vec!["models.narrator".into()],
            owner: Part::Datalake,
            value: None,
            set: false,
            custom: false,
            state: String::new(),
            missing_key: None,
            base: Some("http://127.0.0.1:8612".into()),
            rev: 0,
            elsewhere: None,
            uses: String::new(),
        };
        let (ok, m) = save_model(&home, &mut row, "http://127.0.0.1:11434/v1/chat/completions", "m", "OPENAI_API_KEY");
        assert!(!ok && m.contains("MODEL_KEY_"), "{m}");
        let (ok, m) = save_model(&home, &mut row, "http://127.0.0.1:11434/v1/chat/completions", "", "");
        assert!(!ok && m.contains("model"), "{m}");
        // The Keys screen offers the prefix and refuses any other name.
        let mut app = App::new(home.clone());
        app.stack.push(keys_screen(&home, None));
        app.stack.push(Screen::KeyName { input: "MODEL_KEY_".into(), err: None });
        for c in "narrator".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(app.stack.last(), Some(Screen::KeyValue { name, .. }) if name == "MODEL_KEY_NARRATOR"));
        app.stack.pop();
        app.stack.push(Screen::KeyName { input: "OPENAI_KEY".into(), err: None });
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(app.stack.last(), Some(Screen::KeyName { err: Some(e), .. }) if e.contains("MODEL_KEY_")));
    }
}
