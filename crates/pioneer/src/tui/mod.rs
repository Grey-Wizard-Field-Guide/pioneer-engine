//! The menu in the terminal: draw, read a key, act; long jobs hand the terminal over and come back.

pub mod app;
pub mod view;

use crate::actions;
use crate::paths::Home;
use app::{App, Job};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Block, Paragraph, Wrap};
use std::io::Write;
use std::time::Duration;

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    frame.render_widget(Block::new().style(Style::new().bg(view::BG)), area);
    let inner = Rect { x: area.x + 1, y: area.y + 1, width: area.width.saturating_sub(2), height: area.height.saturating_sub(1) };
    let p = Paragraph::new(app.lines())
        .style(Style::new().bg(view::BG).fg(view::TEXT))
        .wrap(Wrap { trim: false });
    frame.render_widget(p, inner);
}

pub fn run(home: Home) -> anyhow::Result<()> {
    let mut app = App::new(home);
    let mut terminal = ratatui::init();
    let result = (|| -> anyhow::Result<()> {
        loop {
            terminal.draw(|f| draw(f, &app))?;
            if event::poll(Duration::from_millis(1500))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press {
                        app.key(k);
                    }
                }
            }
            if app.check_waiting() {
                terminal.draw(|f| draw(f, &app))?;
                app.run_check();
            }
            if let Some(job) = app.job.take() {
                ratatui::restore();
                run_job(&mut app, job);
                terminal = ratatui::init();
                terminal.clear()?;
            }
            if app.quit {
                return Ok(());
            }
        }
    })();
    ratatui::restore();
    result
}

/// Runs a job in the plain terminal, so downloads show progress and Linux can ask for a password.
fn run_job(app: &mut App, job: Job) {
    let mut progress = |m: &str| {
        println!("  {m}…");
        let _ = std::io::stdout().flush();
    };
    match job {
        Job::Install { req, title, flow } => {
            println!("\n{} › Install › {title}\n", crate::PUBLIC_NAME);
            let report = actions::install(&app.home, &req, &mut progress).unwrap_or_else(|e| actions::Report {
                failed: Some(format!("{e:#}")),
                ..Default::default()
            });
            let retry = report.failed.as_ref().map(|_| flow);
            app.show_result(vec!["Install".into(), title], report, retry);
        }
        Job::Update { title } => {
            println!("\n{} › Update › {title}\n", crate::PUBLIC_NAME);
            let report = actions::update(&app.home, &mut progress).unwrap_or_else(|e| actions::Report {
                failed: Some(format!("{e:#}")),
                ..Default::default()
            });
            app.show_result(vec!["Update".into(), title], report, None);
        }
        Job::LocalOn { accept } => {
            println!("\n{} › Settings › Model services › Local models\n", crate::PUBLIC_NAME);
            let mut report = crate::localmodels::turn_on(&app.home, &accept, &mut progress).unwrap_or_else(|e| actions::Report {
                failed: Some(format!("{e:#}")),
                ..Default::default()
            });
            if report.failed.is_none() {
                progress("Pointing the Summarizer and the Embedder at them");
                report.steps.extend(app::fill_local_slots(&app.home));
            }
            app.show_result(vec!["Model services".into(), "Local models".into()], report, None);
        }
        Job::LocalBackOn | Job::LocalCpu => {
            println!("\n{} › Settings › Model services › Local models\n", crate::PUBLIC_NAME);
            let start = if matches!(job, Job::LocalCpu) { crate::localmodels::run_on_cpu } else { crate::localmodels::turn_back_on };
            let mut report = start(&app.home).unwrap_or_else(|e| actions::Report {
                failed: Some(format!("{e:#}")),
                ..Default::default()
            });
            if report.failed.is_none() {
                progress("Loading both models");
                report.steps.extend(app::fill_local_slots(&app.home));
            }
            app.show_result(vec!["Model services".into(), "Local models".into()], report, None);
        }
        Job::LocalOff | Job::LocalDelete => {
            let delete = matches!(job, Job::LocalDelete);
            println!("\n{} › Settings › Model services › Local models\n", crate::PUBLIC_NAME);
            let mut report = actions::Report::default();
            report.steps.extend(app::empty_local_slots(&app.home));
            let more = if delete { crate::localmodels::delete(&app.home) } else { crate::localmodels::turn_off() };
            report.steps.extend(more.steps);
            app.show_result(vec!["Model services".into(), "Local models".into()], report, None);
        }
        Job::DictationLocal { accept } => {
            println!("\n{} › Settings › Model services › Dictation\n", crate::PUBLIC_NAME);
            let mut report = crate::dictation::turn_on_local(&app.home, &accept, &mut progress).unwrap_or_else(|e| actions::Report {
                failed: Some(format!("{e:#}")),
                ..Default::default()
            });
            if report.failed.is_none() {
                report.notes.push("Next: in the Editor, hold Ctrl+Space (or click the mic) and speak.".into());
            }
            app.show_result(vec!["Model services".into(), "Dictation".into()], report, None);
        }
        Job::Linger(on) => {
            println!("\n{} › Settings › Services › after you log out\n", crate::PUBLIC_NAME);
            if let Err(e) = crate::system::set_lingering(on) {
                if let Some(app::Screen::Service { msg, .. }) = app.stack.last_mut() {
                    *msg = Some((false, e.to_string()));
                }
            }
        }
    }
}
