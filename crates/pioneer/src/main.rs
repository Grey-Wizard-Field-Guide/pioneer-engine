//! `pioneer`: the menu. Install, Settings, Update, Remove, Quit — every action comes back to the menu.
//!
//! `pioneer` opens the menu. For tests only, `pioneer --yes <action> …` runs one action with its answers
//! given on the command line, through the same code the menu uses, and `pioneer --render <keys>` prints
//! the screen the menu shows after those keys.

/// The product's public name, on its title surfaces only (the menu's title, a report's heading). Everything else
/// keeps "Pioneer": the `pioneer` command, `~/.pioneer`, the services' names.
pub const PUBLIC_NAME: &str = "Pioneer Engine";

mod actions;
mod backup;
mod client;
mod config;
mod dictation;
mod localmodels;
mod parts;
mod paths;
mod s3;
mod secrets;
mod system;
mod tui;
mod versions;

use anyhow::{Context, bail};
use parts::{ALL, Part};
use paths::Home;

const USAGE: &str = "pioneer — the Pioneer menu

  pioneer                 open the menu
  pioneer open            open the Editor in your browser
  pioneer backup [<folder>]        back up your memory, to that folder or the one chosen in Settings
  pioneer backup --new <folder>    set up a new backup folder, then back up to it
  pioneer verify <backup> [--deep]    check that a backup is whole
  pioneer restore <backup> [--yes]    bring a backup back; the memory you have now is kept beside it

For tests only:
  pioneer --yes install all|gateway|datalake|memory-builder [--datalake-address A] [--no-linger]
  pioneer --yes remove gateway|datalake|memory-builder|everything [--delete-data] [--remove-pioneer]
  pioneer --yes reachable gateway|datalake|memory-builder on|off
  pioneer --yes port gateway|datalake|memory-builder|seaweedfs|catalog|admin <port>
  pioneer --yes key NAME          (the value is read from standard input)
  pioneer --yes status
  pioneer --yes update
  pioneer --yes models plan       the local models' plan: its id, what it downloads, what this machine needs
  pioneer --yes models on --accept <plan id>    accept that plan's licences, download it and turn the models on
  pioneer --yes models off|back-on|cpu|delete
  pioneer --yes dictation plan    the speech model's plan: its id, its files, whether there is room
  pioneer --yes dictation local --accept <plan id>    accept Parakeet's license, download it, turn dictation on
  pioneer --yes dictation service <address> <model> <key name, or \"\" for none>    use your own speech service
  pioneer --yes dictation off|delete    turn dictation off; delete also deletes the speech model
  pioneer --render [WIDTHxHEIGHT] [key,key,…]   print the screen after those keys (up,down,left,right,enter,esc,space,tab,bs, or text:abc)";

fn main() {
    if let Err(e) = real_main() {
        eprintln!("pioneer: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let home = Home::from_env()?;
    match args.first().map(String::as_str) {
        None => {
            // A repair that fails does not keep the menu shut: Settings › Services shows what runs.
            if let Err(e) = actions::repair_storage(&home, &mut |t| println!("{t}…")) {
                eprintln!("Your memory's storage settings could not be updated: {e:#}");
                std::thread::sleep(std::time::Duration::from_secs(4));
            }
            tui::run(home)
        }
        Some("--version") => {
            println!("pioneer {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        Some("--seaweedfs-identity") => {
            let path = args.get(1).context("--seaweedfs-identity <file>")?;
            actions::write_seaweedfs_identity(&home, std::path::Path::new(path))
        }
        // The local models' start runs this first (their unit): their key, from ~/.pioneer/secrets, into an owner-only file.
        Some("--models-key-file") => {
            let path = args.get(1).context("--models-key-file <file>")?;
            localmodels::write_key_file(&home, std::path::Path::new(path))
        }
        // The Datalake Service's start runs this first (its unit's drop-in): wait for SeaweedFS to answer.
        Some("--wait-for-storage") => {
            let port: u16 = args.get(1).context("--wait-for-storage <port>")?.parse().context("a port number")?;
            s3::wait_until_answers(port, std::time::Duration::from_secs(120))
        }
        Some("open") => {
            for line in actions::open_editor(&home, std::time::Duration::ZERO) {
                println!("{line}");
            }
            Ok(())
        }
        Some(w @ ("backup" | "verify" | "restore")) => backups(&home, w, &args[1..]),
        Some("--yes") => yes(&home, &args[1..]),
        Some("--render") => render(home, &args[1..]),
        Some(other) => bail!("unknown argument {other}\n\n{USAGE}"),
    }
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn part_arg(s: Option<&String>) -> anyhow::Result<Part> {
    s.and_then(|s| Part::from_key(s)).context("name a part: gateway, datalake or memory-builder")
}

fn print_report(title: &str, r: &actions::Report) -> anyhow::Result<()> {
    println!("{PUBLIC_NAME} › {title}");
    for s in &r.steps {
        let mark = match s.ok {
            Some(true) => "✓",
            Some(false) => "✗",
            None => "·",
        };
        println!("  {}{mark} {:<30} {}", "    ".repeat(s.depth as usize), s.label, s.detail);
    }
    for n in &r.notes {
        println!("{n}");
    }
    if let Some(f) = &r.failed {
        println!("{f}");
    }
    if r.all_ok() { Ok(()) } else { bail!("{title} did not finish") }
}

/// The Memory's backups. One folder or backup at most; an option this does not know is refused, not ignored.
fn backups(home: &Home, what: &str, args: &[String]) -> anyhow::Result<()> {
    use std::io::{IsTerminal, Write};
    let option = match what {
        "backup" => "--new",
        "verify" => "--deep",
        _ => "--yes",
    };
    let (options, paths): (Vec<&String>, Vec<&String>) = args.iter().partition(|a| a.starts_with("--"));
    if options.iter().any(|o| *o != option) || paths.len() > 1 {
        bail!("{USAGE}");
    }
    let (on, path) = (!options.is_empty(), paths.first().map(|p| p.as_str()));
    // A closed terminal must not end a restore half way: a line that cannot be shown is dropped.
    let mut progress = |m: &str| drop(writeln!(std::io::stderr(), "  {m}…"));
    if what == "backup" {
        if on && path.is_none() {
            bail!("name the new backup folder: pioneer backup --new <folder>");
        }
        return print_report("Backup", &backup::backup(home, path, on, &mut progress)?);
    }
    let path = path.with_context(|| format!("name the backup: pioneer {what} <backup folder>/<backup>"))?;
    if what == "verify" {
        return print_report("Verify", &backup::verify(home, path, on, &mut progress)?);
    }
    println!("{}", backup::restore_question(home, path)?);
    if !on {
        if !std::io::stdin().is_terminal() {
            bail!("nobody to ask; add --yes to go ahead");
        }
        print!("Restore it? Type yes: ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case("yes") {
            println!("Nothing was changed.");
            return Ok(());
        }
    }
    print_report("Restore", &backup::restore(home, path, &mut progress)?)
}

fn yes(home: &Home, args: &[String]) -> anyhow::Result<()> {
    let mut progress = |m: &str| eprintln!("  {m}…");
    match args.first().map(String::as_str) {
        Some("install") => {
            let parts = match args.get(1).map(String::as_str) {
                Some("all") => ALL.to_vec(),
                _ => vec![part_arg(args.get(1))?],
            };
            let req = actions::InstallRequest {
                parts,
                datalake_address: value(args, "--datalake-address").unwrap_or("").to_string(),
                linger: !flag(args, "--no-linger"),
            };
            let r = actions::install(home, &req, &mut progress)?;
            print_report("Install", &r)
        }
        Some("remove") => {
            let r = if args.get(1).map(String::as_str) == Some("everything") {
                actions::remove_everything(home, flag(args, "--delete-data"), flag(args, "--remove-pioneer"))?
            } else {
                actions::remove(home, part_arg(args.get(1))?, flag(args, "--delete-data"))?
            };
            print_report("Remove", &r)
        }
        Some("reachable") => {
            let part = part_arg(args.get(1))?;
            let on = match args.get(2).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => bail!("reachable <part> on|off"),
            };
            if on {
                let risk = if part == Part::Gateway {
                    "anyone on a network that can reach this port can run agents and commands as your user"
                } else {
                    "anything on that network can reach it"
                };
                println!(
                    "Turned on, {} listens on this machine's network. Pioneer has no login: {risk}. Turn it on \
                     only on a private network you trust, such as your personal Tailscale tailnet.",
                    part.service_name()
                );
            }
            print_report("Settings › Services", &actions::set_reachable(home, part, on)?)
        }
        Some("port") => {
            let which = match args.get(1).map(String::as_str) {
                Some("seaweedfs") => actions::PortOf::SeaweedS3,
                Some("catalog") => actions::PortOf::SeaweedCatalog,
                Some("admin") => actions::PortOf::SeaweedAdmin,
                _ => actions::PortOf::Part(part_arg(args.get(1))?),
            };
            let port: u16 = args.get(2).context("port <which> <number>")?.parse()?;
            print_report("Settings › Ports", &actions::set_port(home, which, port)?)
        }
        Some("key") => {
            let name = args.get(1).context("key NAME")?;
            let mut v = String::new();
            std::io::stdin().read_line(&mut v)?;
            let mut s = secrets::Secrets::load(home)?;
            s.set(name, v.trim_end_matches(['\n', '\r']))?;
            s.save(home)?;
            println!("{name} set");
            Ok(())
        }
        Some("status") => {
            let c = config::Config::load(home)?;
            for p in ALL {
                let (state, place, addr) = tui::app::service_summary(&c, p);
                println!("{:<28} {:<14} {:<14} {}", p.service_name(), state, place, addr);
            }
            println!("after logout: {}", if system::lingering() { "keeps running" } else { "stops" });
            Ok(())
        }
        Some("update") => print_report("Update", &actions::update(home, &mut progress)?),
        Some("models") => models(home, &args[1..], &mut progress),
        Some("dictation") => dictation(home, &args[1..], &mut progress),
        _ => bail!("{USAGE}"),
    }
}

/// The local models, through the same calls as Settings › Model services › Local models. `on` needs the plan's id,
/// as the menu's "I accept" hands it over: a plan that changed since is refused, nothing downloaded.
fn models(home: &Home, args: &[String], progress: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    let title = "Settings › Model services › Local models";
    let mut r = actions::Report::default();
    match args.first().map(String::as_str) {
        Some("plan") => {
            let p = localmodels::plan(home)?;
            println!("plan {}\nprofile {}\nready {}", p.id, p.profile, if p.ready { "yes" } else { "no" });
            for f in &p.files {
                println!("file {} {} {} {}", f.kind, f.licence, f.size, if f.present { "present" } else { "download" });
            }
            for n in &p.needs {
                println!("needs {}", n.library);
            }
            return Ok(());
        }
        Some("on") => {
            let accept = value(args, "--accept").context("models on --accept <plan id>")?;
            r = localmodels::turn_on(home, accept, progress)?;
            if r.failed.is_none() {
                r.steps.extend(tui::app::fill_local_slots(home));
            }
        }
        Some(w @ ("back-on" | "cpu")) => {
            r = if w == "cpu" { localmodels::run_on_cpu(home)? } else { localmodels::turn_back_on(home)? };
            if r.failed.is_none() {
                r.steps.extend(tui::app::fill_local_slots(home));
            }
        }
        Some(w @ ("off" | "delete")) => {
            r.steps.extend(tui::app::empty_local_slots(home));
            let more = if w == "delete" { localmodels::delete(home) } else { localmodels::turn_off() };
            r.steps.extend(more.steps);
        }
        _ => bail!("models plan|on --accept <plan id>|off|back-on|cpu|delete"),
    }
    print_report(title, &r)
}

/// Dictation, through the same calls as Settings › Model services › Dictation. `local` needs the speech plan's
/// id, as the menu's "I accept" hands it over.
fn dictation(home: &Home, args: &[String], progress: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    let title = "Settings › Model services › Dictation";
    if args.first().map(String::as_str) == Some("plan") {
        let p = dictation::plan(home)?;
        println!("plan {}
ready {}
download {}", p.id, if p.ready { "yes" } else { "no" }, p.download_bytes);
        for m in &p.models {
            println!("model {} {} {}", m.id, m.licence, m.path.display());
            for f in &m.files {
                println!("file {} {} {}", f.file, f.size, if f.present { "present" } else { "download" });
            }
        }
        return Ok(());
    }
    if !Part::Gateway.here(&config::Config::load(home)?) {
        bail!("the Editor isn't installed on this machine: dictation is set where it runs");
    }
    let r = match args.first().map(String::as_str) {
        Some("local") => dictation::turn_on_local(home, value(args, "--accept").context("dictation local --accept <plan id>")?, progress)?,
        Some("service") => {
            let (url, model, key) = (args.get(1), args.get(2), args.get(3));
            let (Some(url), Some(model), Some(key)) = (url, model, key) else { bail!("dictation service <address> <model> <key name or \"\">") };
            tui::app::dictation_fields_ok(url, model, key).map_err(anyhow::Error::msg)?;
            dictation::turn_on_service(home, url.trim(), model.trim(), key.trim())?
        }
        Some(w @ ("off" | "delete")) => dictation::turn_off(home, w == "delete")?,
        _ => bail!("dictation plan|local --accept <plan id>|service <address> <model> <key>|off|delete"),
    };
    print_report(title, &r)
}

/// Prints the screen the menu shows after a list of keys, as plain text (or with colours when
/// `PIONEER_RENDER_ANSI=1`). Jobs the keys would start (install, update) are not run.
fn render(home: Home, args: &[String]) -> anyhow::Result<()> {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let (mut w, mut h) = (100u16, 30u16);
    let mut keys = "";
    for a in args {
        if let Some((a, b)) = a.split_once('x').filter(|(a, _)| a.chars().all(|c| c.is_ascii_digit()) && !a.is_empty()) {
            w = a.parse()?;
            h = b.parse()?;
        } else {
            keys = a;
        }
    }
    let mut app = tui::app::App::new(home);
    for k in keys.split(',').filter(|k| !k.is_empty()) {
        let codes: Vec<KeyCode> = match k {
            "up" => vec![KeyCode::Up],
            "down" => vec![KeyCode::Down],
            "left" => vec![KeyCode::Left],
            "right" => vec![KeyCode::Right],
            "enter" => vec![KeyCode::Enter],
            "esc" => vec![KeyCode::Esc],
            "space" => vec![KeyCode::Char(' ')],
            "tab" => vec![KeyCode::Tab],
            "bs" => vec![KeyCode::Backspace],
            t if t.starts_with("text:") => t[5..].chars().map(KeyCode::Char).collect(),
            other => bail!("unknown key {other}"),
        };
        for code in codes {
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
            app.job = None;
        }
    }
    let backend = ratatui::backend::TestBackend::new(w, h);
    let mut term = ratatui::Terminal::new(backend)?;
    term.draw(|f| tui::draw(f, &app))?;
    let buf = term.backend().buffer().clone();
    let ansi = std::env::var("PIONEER_RENDER_ANSI").is_ok_and(|v| v == "1");
    for y in 0..buf.area.height {
        let mut line = String::new();
        let mut last: Option<(ratatui::style::Color, ratatui::style::Color, bool)> = None;
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            if ansi {
                let style = (cell.fg, cell.bg, cell.modifier.contains(ratatui::style::Modifier::BOLD));
                if last != Some(style) {
                    line.push_str(&ansi_of(style));
                    last = Some(style);
                }
            }
            line.push_str(cell.symbol());
        }
        if ansi {
            line.push_str("\x1b[0m");
            println!("{line}");
        } else {
            println!("{}", line.trim_end());
        }
    }
    Ok(())
}

fn ansi_of((fg, bg, bold): (ratatui::style::Color, ratatui::style::Color, bool)) -> String {
    let rgb = |c: ratatui::style::Color, base: u8| match c {
        ratatui::style::Color::Rgb(r, g, b) => format!("\x1b[{base};2;{r};{g};{b}m"),
        _ => String::new(),
    };
    format!("\x1b[0m{}{}{}", if bold { "\x1b[1m" } else { "" }, rgb(fg, 38), rgb(bg, 48))
}
