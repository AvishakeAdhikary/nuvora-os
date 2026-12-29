//! Building blocks of the text interface. Arrow keys, Enter and Esc are enough everywhere.
use anyhow::Result;
use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{cursor, execute, terminal};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget, Wrap};
use std::io::{Stdout, stdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Set when the system asks the program to end.
pub static END: AtomicBool = AtomicBool::new(false);
pub const RED: Color = Color::LightRed;
pub const DIM: Color = Color::Gray;
/// Signed out after this long without a key.
pub const IDLE: Duration = Duration::from_secs(300);

pub fn bold() -> Style {
    Style::new().fg(Color::White).add_modifier(Modifier::BOLD)
}
/// The person pressed Esc, or nobody pressed anything for a long time.
#[derive(Debug, PartialEq)]
pub enum Left {
    Back,
    Idle,
}
pub type Answer<T> = Result<std::result::Result<T, Left>>;

#[derive(Clone)]
pub struct Field {
    pub label: String,
    pub value: String,
    pub hidden: bool,
    pub note: String,
}
pub fn field(label: &str, value: &str, note: &str) -> Field {
    Field { label: label.into(), value: value.into(), hidden: false, note: note.into() }
}
pub fn secret(label: &str, note: &str) -> Field {
    Field { hidden: true, ..field(label, "", note) }
}

pub struct Ui {
    pub term: Terminal<CrosstermBackend<Stdout>>,
    pub touched: Instant,
}
impl Ui {
    pub fn start() -> Result<Ui> {
        terminal::enable_raw_mode()?;
        measure();
        execute!(stdout(), terminal::Clear(terminal::ClearType::All), cursor::Hide)?;
        Ok(Ui { term: Terminal::new(CrosstermBackend::new(stdout()))?, touched: Instant::now() })
    }
    pub fn stop(&mut self) {
        let _ = execute!(stdout(), terminal::Clear(terminal::ClearType::All), cursor::MoveTo(0, 0), cursor::Show);
        let _ = terminal::disable_raw_mode();
    }
    /// The next key, or nothing after `wait`.
    pub fn key(&mut self, wait: Duration) -> Result<Option<KeyEvent>> {
        let some = event::poll(wait);
        // Every window waits here, so all of them close at once and a shutdown is not held up.
        if END.load(Ordering::Relaxed) {
            anyhow::bail!("asked to stop");
        }
        if !some? {
            return Ok(None);
        }
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                self.touched = Instant::now();
                Ok(Some(k))
            }
            Event::Resize(..) => {
                self.term.autoresize()?;
                Ok(None)
            }
            _ => Ok(None),
        }
    }
    fn idle(&self) -> bool {
        self.touched.elapsed() > IDLE
    }
    /// A list. Typing letters narrows it down, which matters for 400 time zones.
    pub fn pick(&mut self, title: &str, text: &str, items: &[String], start: usize) -> Answer<usize> {
        let (mut at, mut search) = (start, String::new());
        loop {
            let hits: Vec<usize> = (0..items.len()).filter(|i| search.is_empty() || items[*i].to_lowercase().contains(&search.to_lowercase())).collect();
            if !hits.contains(&at) {
                at = hits.first().copied().unwrap_or(0);
            }
            let pos = hits.iter().position(|i| *i == at).unwrap_or(0);
            let long = items.len() > 12;
            self.term.draw(|f| {
                let help = if long { "Up/Down choose   type to search   Enter OK   Esc back" } else { "Up/Down choose   Enter OK   Esc back" };
                let rows = (hits.len().max(1) as u16).min(14);
                let r = window(f, title, text, rows + if long { 2 } else { 0 }, help);
                let mut y = r.y;
                if long {
                    put(f, Line::from(vec![Span::styled("Search: ", DIM), Span::styled(format!("{search}_"), bold())]), Rect { height: 1, ..r });
                    y += 2;
                }
                let room = (r.bottom().saturating_sub(y)).max(1) as usize;
                let from = pos.saturating_sub(room / 2).min(hits.len().saturating_sub(room));
                for (n, i) in hits.iter().enumerate().skip(from).take(room) {
                    let on = n == pos;
                    let style = if on { Style::new().fg(Color::White).bg(Color::Red).add_modifier(Modifier::BOLD) } else { Style::new().fg(DIM) };
                    let s = format!("{} {:<w$}", if on { ">" } else { " " }, items[*i], w = r.width.saturating_sub(3) as usize);
                    put(f, Paragraph::new(s).style(style), Rect { y: y + (n - from) as u16, height: 1, ..r });
                }
                if hits.is_empty() {
                    put(f, Paragraph::new("Nothing matches.").style(DIM), Rect { y, height: 1, ..r });
                }
            })?;
            let step = |by: isize| hits.get((pos as isize + by).clamp(0, hits.len() as isize - 1).max(0) as usize).copied();
            match self.key(Duration::from_secs(1))?.map(|k| k.code) {
                Some(KeyCode::Up) if !hits.is_empty() => at = if pos == 0 { hits[hits.len() - 1] } else { hits[pos - 1] },
                Some(KeyCode::Down | KeyCode::Tab) if !hits.is_empty() => at = hits[(pos + 1) % hits.len()],
                Some(KeyCode::PageUp) => at = step(-10).unwrap_or(at),
                Some(KeyCode::PageDown) => at = step(10).unwrap_or(at),
                Some(KeyCode::Enter) if !hits.is_empty() => return Ok(Ok(at)),
                Some(KeyCode::Esc) if search.is_empty() => return Ok(Err(Left::Back)),
                Some(KeyCode::Esc) => search.clear(),
                Some(KeyCode::Backspace) => drop(search.pop()),
                Some(KeyCode::Char(c)) if long => search.push(c),
                None if self.idle() => return Ok(Err(Left::Idle)),
                _ => {}
            }
        }
    }
    /// Lines to fill in. `check` says what is wrong, if anything.
    pub fn form(&mut self, title: &str, text: &str, mut fields: Vec<Field>, check: impl Fn(&[String]) -> Result<()>) -> Answer<Vec<String>> {
        let (mut at, mut wrong) = (0, String::new());
        loop {
            self.term.draw(|f| {
                let r = window(f, title, text, fields.len() as u16 * 3 + 2, "Tab/Up/Down move   Enter next   Esc back");
                for (i, x) in fields.iter().enumerate() {
                    let y = r.y + i as u16 * 3;
                    if y + 1 >= r.bottom() {
                        break;
                    }
                    let shown = if x.hidden { "*".repeat(x.value.chars().count()) } else { x.value.clone() };
                    let w = r.width.saturating_sub(4) as usize;
                    // The end of a long text matters while typing.
                    let shown: String = shown.chars().skip(shown.chars().count().saturating_sub(w)).collect();
                    let on = i == at;
                    put(f, Line::from(vec![Span::styled(x.label.clone(), if on { bold() } else { Style::new().fg(DIM) }), Span::styled(format!("  {}", x.note), Style::new().fg(Color::DarkGray))]), Rect { y, height: 1, ..r });
                    let line = Line::from(vec![Span::styled(if on { "> " } else { "  " }, RED), Span::styled(shown, Color::White), Span::styled(if on { "_" } else { "" }, RED)]);
                    put(f, line, Rect { y: y + 1, height: 1, ..r });
                }
                put(f, Paragraph::new(wrong.as_str()).style(Style::new().fg(Color::Yellow)).wrap(Wrap { trim: true }), Rect { y: r.bottom().saturating_sub(2), height: 2, ..r });
            })?;
            let last = fields.len() - 1;
            match self.key(Duration::from_secs(1))? {
                Some(k) => match k.code {
                    KeyCode::Esc => return Ok(Err(Left::Back)),
                    KeyCode::Up | KeyCode::BackTab => at = at.saturating_sub(1),
                    KeyCode::Down | KeyCode::Tab => at = (at + 1).min(last),
                    KeyCode::Enter if at < last => at += 1,
                    KeyCode::Enter => {
                        let v: Vec<String> = fields.iter().map(|x| if x.hidden { x.value.clone() } else { x.value.trim().to_owned() }).collect();
                        match check(&v) {
                            Ok(()) => return Ok(Ok(v)),
                            Err(e) => wrong = format!("{e:#}"),
                        }
                    }
                    KeyCode::Backspace => drop(fields[at].value.pop()),
                    KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => fields[at].value.clear(),
                    KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) && fields[at].value.len() < 2000 => fields[at].value.push(c),
                    _ => {}
                },
                None if self.idle() => return Ok(Err(Left::Idle)),
                None => {}
            }
        }
    }
    /// A text to read. Longer ones scroll.
    pub fn note(&mut self, title: &str, text: &str) -> Answer<()> {
        let mut top = 0u16;
        loop {
            let all = text.lines().count() as u16;
            self.term.draw(|f| {
                let r = window(f, title, "", all.min(40), "Up/Down scroll   Enter OK");
                top = top.min(all.saturating_sub(r.height));
                put(f, Paragraph::new(text).style(Style::new().fg(Color::White)).wrap(Wrap { trim: false }).scroll((top, 0)), r);
            })?;
            match self.key(Duration::from_secs(1))?.map(|k| k.code) {
                Some(KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q')) => return Ok(Ok(())),
                Some(KeyCode::Down) => top = top.saturating_add(1),
                Some(KeyCode::Up) => top = top.saturating_sub(1),
                Some(KeyCode::PageDown) => top = top.saturating_add(10),
                Some(KeyCode::PageUp) => top = top.saturating_sub(10),
                None if self.idle() => return Ok(Err(Left::Idle)),
                _ => {}
            }
        }
    }
    pub fn sure(&mut self, title: &str, text: &str, yes: &str) -> Result<bool> {
        Ok(self.pick(title, text, &["No, go back".into(), yes.into()], 0)? == Ok(1))
    }
    /// Run something slow while a sign of life turns.
    pub fn wait<T: Send>(&mut self, title: &str, work: impl FnOnce(&dyn Fn(&str)) -> T + Send) -> Result<T> {
        let (say, heard) = mpsc::channel::<String>();
        std::thread::scope(|s| {
            let t = s.spawn(move || work(&|m: &str| drop(say.send(m.to_owned()))));
            let (mut now, mut n) = (String::new(), 0usize);
            while !t.is_finished() {
                now = heard.try_iter().last().unwrap_or(now);
                let spin = ['|', '/', '-', '\\'][n % 4];
                let bar: String = (0..24).map(|i| if (i + 24 - n % 24) % 24 < 6 { '█' } else { '░' }).collect();
                self.term.draw(|f| {
                    let r = window(f, title, "", 3, "Please wait");
                    put(f, Line::from(vec![Span::styled(format!("{spin} "), RED), Span::styled(now.as_str(), Color::White)]), Rect { height: 1, ..r });
                    put(f, Line::styled(bar, RED), Rect { y: r.y + 2, height: 1, ..r });
                })?;
                n += 1;
                // Keys pressed meanwhile would otherwise answer the next question.
                while event::poll(Duration::ZERO)? {
                    event::read()?;
                }
                std::thread::sleep(Duration::from_millis(90));
            }
            self.touched = Instant::now();
            t.join().map_err(|_| anyhow::anyhow!("the work stopped unexpectedly"))
        })
    }
}
/// Windows can be tiny. What does not fit is left out, because drawing outside the screen would end the program.
pub fn put(f: &mut Frame, w: impl Widget, r: Rect) {
    let r = r.intersection(f.area());
    if !r.is_empty() {
        f.render_widget(w, r);
    }
}
/// The frame around everything: a line at the top, the keys at the bottom.
pub fn chrome(f: &mut Frame, help: &str) -> Rect {
    let a = f.area();
    let host = common::hw::read("/etc/hostname").unwrap_or_default();
    let (h, m) = common::screen::clock();
    put(f, Clear, a);
    let right = format!("{h:02}:{m:02} ");
    let bar = Style::new().fg(Color::White).bg(Color::Red).add_modifier(Modifier::BOLD);
    put(f, Paragraph::new(format!(" NuvoraOS  {host}")).style(bar), Rect { height: 1.min(a.height), ..a });
    put(f, Paragraph::new(right).right_aligned().style(bar), Rect { height: 1.min(a.height), ..a });
    put(f, Paragraph::new(help).centered().style(Style::new().fg(DIM)), Rect { y: a.bottom().saturating_sub(1), height: 1.min(a.height), ..a });
    Rect { x: a.x, y: a.y + 1, width: a.width, height: a.height.saturating_sub(2) }
}
/// A window in the middle with a text above. Returns the room for the content.
fn window(f: &mut Frame, title: &str, text: &str, rows: u16, help: &str) -> Rect {
    let a = chrome(f, help);
    let w = a.width.min(76);
    let text = fold(text, w.saturating_sub(6) as usize);
    let lines = text.len() as u16;
    let head = if lines > 0 { lines + 1 } else { 0 };
    let h = (rows + head + 4).min(a.height);
    let r = Rect { x: a.x + (a.width - w) / 2, y: a.y + (a.height - h) / 2, width: w, height: h };
    put(f, Block::bordered().border_type(BorderType::Plain).border_style(Style::new().fg(Color::DarkGray)).title(Span::styled(format!(" {title} "), bold())), r);
    let inner = Rect { x: r.x + 3, y: r.y + 2, width: r.width.saturating_sub(6), height: r.height.saturating_sub(4) };
    put(f, Paragraph::new(text.join("\n")).style(Style::new().fg(DIM)), Rect { height: lines.min(inner.height), ..inner });
    Rect { y: inner.y + head.min(inner.height), height: inner.height.saturating_sub(head), ..inner }
}
/// Break at spaces, keeping the line breaks that are there.
fn fold(s: &str, n: usize) -> Vec<String> {
    let mut out = vec![];
    for l in s.lines() {
        let mut now = String::new();
        for w in l.split(' ') {
            if !now.is_empty() && now.chars().count() + 1 + w.chars().count() > n {
                out.push(std::mem::take(&mut now));
            } else if !now.is_empty() {
                now.push(' ');
            }
            now.push_str(w);
        }
        out.push(now);
    }
    out
}
/// A serial line does not say how large the window at its other end is, so ask the window itself.
fn measure() {
    use std::io::Write;
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(0, libc::TIOCGWINSZ, &mut ws) } != 0 || ws.ws_col > 0 {
        return;
    }
    print!("\x1b7\x1b[999;999H\x1b[6n\x1b8");
    let _ = stdout().flush();
    let mut got = vec![];
    let end = Instant::now() + Duration::from_millis(600);
    while Instant::now() < end && !got.ends_with(b"R") && got.len() < 32 {
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        let mut b = [0u8; 1];
        if unsafe { libc::poll(&mut p, 1, 100) } > 0 && unsafe { libc::read(0, b.as_mut_ptr().cast(), 1) } == 1 {
            got.push(b[0]);
        }
    }
    let (r, c) = answer(&got).unwrap_or((24, 80));
    (ws.ws_row, ws.ws_col) = (r.clamp(10, 200), c.clamp(40, 400));
    unsafe { libc::ioctl(0, libc::TIOCSWINSZ, &ws) };
}
fn answer(b: &[u8]) -> Option<(u16, u16)> {
    let s = std::str::from_utf8(b).ok()?;
    let (r, c) = s.rsplit_once("\x1b[")?.1.strip_suffix('R')?.split_once(';')?;
    Some((r.parse().ok()?, c.parse().ok()?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_size_of_a_serial_window() {
        assert_eq!(super::answer(b"\x1b[50;132R"), Some((50, 132)));
        assert_eq!(super::answer(b"x\x1b[24;80R"), Some((24, 80)));
        assert_eq!(super::answer(b""), None);
    }
}
