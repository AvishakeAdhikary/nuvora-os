//! The screen of a NuvoraOS machine, on HDMI and over the serial cable: a start animation, the guided setup, the
//! state of the server and a small menu. Characters only, so it needs no graphics system.
mod api;
mod art;
mod install;
mod menu;
mod setup;
mod ui;

use anyhow::Result;
use common::hw;
use common::screen;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use ui::{DIM, END, RED, Ui, bold, chrome};

extern "C" fn end(_: libc::c_int) {
    END.store(true, Ordering::Relaxed);
}
fn main() {
    unsafe {
        libc::signal(libc::SIGTERM, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGHUP, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    let mut ui = match Ui::start() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("this terminal cannot be used: {e:#}");
            std::process::exit(1);
        }
    };
    let r = run(&mut ui);
    ui.stop();
    if let Err(e) = r.or_else(|e| if END.load(Ordering::Relaxed) { Ok(()) } else { Err(e) }) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
fn run(ui: &mut Ui) -> Result<()> {
    if screen::shared().is_none() || std::env::args().any(|a| a == "--animate") {
        animate(ui)?;
    }
    let mut api = api::Api::default();
    let r = serve(ui, &mut api);
    // Nobody stays signed in behind a program that has ended.
    api.sign_out();
    r
}
fn serve(ui: &mut Ui, api: &mut api::Api) -> Result<()> {
    let mut left = false;
    while !END.load(Ordering::Relaxed) {
        let code = screen::shared().filter(|s| s.setup).and_then(|_| screen::setup_code());
        if let (Some(c), false) = (&code, left) {
            if !setup::run(ui, api, c)? {
                left = true;
                continue;
            }
            menu::run(ui, api)?;
        }
        if status(ui, code.as_deref())? {
            match &code {
                Some(_) => left = false,
                None => {
                    if menu::sign_in(ui, api)? {
                        menu::run(ui, api)?;
                    }
                }
            }
        }
    }
    Ok(())
}
/// Until the dashboard is there. After two minutes the state matters more than the logo.
fn animate(ui: &mut Ui) -> Result<()> {
    let film = art::Film::load();
    let start = Instant::now();
    loop {
        let t = start.elapsed().as_secs_f32();
        if END.load(Ordering::Relaxed) || t > 120.0 || t > film.intro_seconds() + 0.4 && screen::shared().is_some() {
            return Ok(());
        }
        ui.term.draw(|f| {
            let a = f.area();
            film.draw(t, Rect { height: a.height.saturating_sub(1), ..a }, f.buffer_mut());
            if t > film.intro_seconds() {
                ui::put(f, Paragraph::new("Starting").centered().style(Style::new().fg(Color::DarkGray)), Rect { y: a.bottom().saturating_sub(1), height: 1.min(a.height), ..a });
            }
        })?;
        // The breathing star needs fewer frames, which leaves the processor to the start.
        ui.key(Duration::from_millis(if t < film.intro_seconds() { 66 } else { 130 }))?;
    }
}
fn meter(name: &str, used: u64, total: u64, width: usize) -> Line<'static> {
    let share = if total > 0 { used as f32 / total as f32 } else { 0.0 };
    let n = (share * width as f32).round() as usize;
    let gb = |v: u64| format!("{:.1}", v as f64 / (1u64 << 30) as f64);
    Line::from(vec![Span::styled(format!("{name:<11}"), DIM), Span::styled("█".repeat(n), if share > 0.9 { Color::Yellow } else { RED }), Span::styled("░".repeat(width.saturating_sub(n)), Color::DarkGray), Span::raw(format!("  {} of {} GB", gb(used), gb(total)))])
}
/// The state of the server. True when somebody wants to do something.
fn status(ui: &mut Ui, code: Option<&str>) -> Result<bool> {
    let mut times = hw::cpu_times();
    let (mut cpu, mut n) = (0.0, 0u32);
    loop {
        if END.load(Ordering::Relaxed) {
            return Ok(false);
        }
        if n % 2 == 0 {
            let t = hw::cpu_times();
            cpu = hw::cpu_percent(&times, &t).first().copied().unwrap_or(cpu);
            times = t;
        }
        let shared = screen::shared();
        // Set up in a browser meanwhile.
        if code.is_some() && shared.as_ref().is_some_and(|s| !s.setup) {
            return Ok(false);
        }
        let (m, d, addresses) = (hw::memory(), hw::space(&common::apps_dir()), screen::addresses());
        let host = hw::read("/etc/hostname").unwrap_or_default();
        let mut l: Vec<Line> = vec![];
        l.push(Line::from(vec![Span::styled("Dashboard  ", DIM), Span::styled(addresses.first().map_or("no network. Is the cable plugged in?".to_owned(), |a| match a.1 { std::net::IpAddr::V6(x) => format!("http://[{x}]/"), x => format!("http://{x}/") }), bold())]));
        l.push(Line::from(vec![Span::raw("           "), Span::raw(format!("http://{host}.local/"))]));
        // Half of it is far more than anybody could imitate, and fits on one line.
        if let Some(f) = shared.as_ref().and_then(|s| s.authority.get(..47)) {
            l.push(Line::from(vec![Span::styled("Certificate", DIM), Span::raw(format!(" {f}"))]));
        }
        if let Some(c) = code {
            l.push(Line::raw(""));
            l.push(Line::from(vec![Span::styled("Setup code ", DIM), Span::styled(c.to_owned(), Style::new().fg(RED).add_modifier(Modifier::BOLD)), Span::raw("   Open the address, or press Enter to set it up here.")]));
        }
        l.push(Line::raw(""));
        l.push(Line::from(vec![Span::styled("Processor  ", DIM), Span::raw(format!("{cpu:.0} %")), Span::raw(screen::hottest().map_or(String::new(), |t| format!("   {t:.0} C"))), Span::styled(format!("   up {}", screen::uptime()), DIM)]));
        l.push(meter("Memory", m.total.saturating_sub(m.available), m.total, 24));
        if let Some(d) = d {
            l.push(meter("Storage", d.total.saturating_sub(d.available), d.total, 24));
        }
        match &shared {
            Some(s) => {
                l.push(Line::from(vec![Span::styled("Apps       ", DIM), Span::raw(format!("{} of {} running", s.running, s.installed))]));
                l.push(Line::raw(""));
                if s.alerts.is_empty() {
                    l.push(Line::styled("No problems.", DIM));
                }
                for (level, t) in s.alerts.iter().take(5) {
                    l.push(Line::from(vec![Span::styled("■ ", match level.as_str() { "bad" => RED, "warn" => Color::Yellow, _ => Color::DarkGray }), Span::raw(t.clone())]));
                }
            }
            None => l.push(Line::styled("The dashboard service does not answer yet.", Color::Yellow)),
        }
        l.push(Line::raw(""));
        l.push(Line::styled(format!("NuvoraOS {}   {}", common::release("NUVORA_VERSION").unwrap_or_default(), hw::board().unwrap_or_default()), Color::DarkGray));
        ui.term.draw(|f| {
            let a = chrome(f, if code.is_some() { "Enter: set up here" } else { "Enter: sign in" });
            let (w, h) = (a.width.min(74), (l.len() as u16).min(a.height));
            ui::put(f, Paragraph::new(l), Rect { x: a.x + (a.width - w) / 2, y: a.y + (a.height - h) / 2, width: w, height: h });
        })?;
        n += 1;
        if let Some(k) = ui.key(Duration::from_secs(1))? {
            if matches!(k.code, KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Esc) {
                return Ok(true);
            }
        }
    }
}
