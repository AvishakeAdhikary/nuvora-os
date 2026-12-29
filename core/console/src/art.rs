//! The start animation. All frames were drawn beforehand by scripts/bake-console.mjs.
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

const BAKED: &str = include_str!("frames.txt");
pub struct Film {
    pub width: u16,
    pub height: u16,
    rate: f32,
    intro: usize,
    frames: Vec<Vec<&'static str>>,
}
impl Film {
    pub fn load() -> Film {
        let mut l = BAKED.lines();
        let n: Vec<usize> = l.next().unwrap_or("").split(' ').filter_map(|n| n.parse().ok()).collect();
        let rest: Vec<&str> = l.collect();
        Film { width: n[0] as u16, height: n[1] as u16, rate: n[2] as f32, intro: n[3], frames: rest.chunks(n[1] * 2).map(<[_]>::to_vec).collect() }
    }
    /// The logo draws itself once. After that the star breathes, which shows that the system is alive.
    pub fn draw(&self, seconds: f32, area: Rect, buf: &mut Buffer) {
        let i = (seconds * self.rate) as usize;
        let i = if i < self.intro { i } else { self.intro + (i - self.intro) % (self.frames.len() - self.intro) };
        let (x0, y0) = (area.x + area.width.saturating_sub(self.width) / 2, area.y + area.height.saturating_sub(self.height) / 2);
        // On a smaller screen the middle is shown.
        let (left, top) = (self.width.saturating_sub(area.width) as usize / 2, self.height.saturating_sub(area.height) as usize / 2);
        let (glyphs, colors) = self.frames[i].split_at(self.height as usize);
        for (y, (g, c)) in glyphs.iter().zip(colors).skip(top).enumerate() {
            for (x, (g, c)) in g.chars().zip(c.chars()).skip(left).enumerate() {
                let Some(cell) = buf.cell_mut((x0 + x as u16, y0 + y as u16)) else { continue };
                if g == ' ' || y0 + y as u16 >= area.bottom() || x0 + x as u16 >= area.right() {
                    continue;
                }
                let one = |c| match c { 'r' => Color::LightRed, 'd' => Color::Red, 'g' => Color::DarkGray, _ => Color::White };
                cell.set_char(g);
                match c {
                    'W' => cell.set_fg(Color::White).set_bg(Color::Red),
                    'R' => cell.set_fg(Color::LightRed).set_bg(Color::Gray),
                    c => cell.set_fg(one(c)),
                };
            }
        }
    }
    pub fn intro_seconds(&self) -> f32 {
        self.intro as f32 / self.rate
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_frame_is_complete() {
        let f = Film::load();
        assert!(f.width <= 80 && f.height <= 22, "fits an 80 by 24 screen with a line below");
        assert!(f.frames.len() > f.intro && f.frames.iter().all(|x| x.len() == f.height as usize * 2));
        for x in &f.frames {
            let (g, c) = x.split_at(f.height as usize);
            assert!(g.iter().zip(c).all(|(g, c)| g.chars().count() == c.chars().count()));
        }
        for (w, h) in [(80, 24), (240, 67), (20, 5)] {
            let area = Rect::new(0, 0, w, h);
            let mut b = Buffer::empty(area);
            f.draw(9.0, area, &mut b);
            assert!(b.content.iter().any(|c| c.symbol() != " "));
        }
    }
}
