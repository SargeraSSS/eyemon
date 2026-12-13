//! The bonsai: the one skin with a long memory. It grows while things are
//! calm (an adult after about three days), drops yellowing leaves on errors,
//! wilts when memory runs out, stands bare and grey while the service is
//! down, and blossoms after a steady recovery. It never dies; leaves grow
//! back over hours. `eyemon --reset-bonsai` plants a new one.
//!
//! The tree is grown from a seed kept in `bonsai.toml` in the state
//! directory, so it stays the same tree between runs. Every part of it has a
//! birth (0..1 of the way from the root), and the age shows the parts born so
//! far: growing never reshuffles the tree.

use std::path::{Path, PathBuf};

use eyemon_core::color::{Color, Rgb};
use eyemon_core::model::Level;
use eyemon_core::mood::smoothstep;
use eyemon_core::preset::ResolvedMapping;
use eyemon_core::signals::Signals;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use super::{MoodWidget, Paint, RenderCtx, Rng, SkinEnv, ease, source_label};
use crate::tui::to_tui;

/// The state file, in the state directory.
pub const FILE: &str = "bonsai.toml";
/// Calm seconds until the tree is fully grown.
pub const ADULT_S: f64 = 3.0 * 86_400.0;
/// A new tree starts as a sapling of this age.
const SAPLING: f64 = 0.08;
/// Down time costs this share of itself in age.
const DOWN_COST: f64 = 0.1;
/// Lost leaves grow back in about this long.
const REGROW_S: f32 = 3.0 * 3600.0;
/// Yellow leaves turn green again in about this long.
const GREEN_S: f32 = 3600.0;
/// A recovery has to hold this long before the tree blossoms.
const RECOVERED_S: f32 = 300.0;
/// And then it blossoms for this long.
const BLOOM_S: f32 = 3600.0;
/// The state is written this often.
const SAVE_EVERY_S: f32 = 60.0;

const GREEN: Rgb = Rgb::new(96, 176, 88);
const GREEN_LIGHT: Rgb = Rgb::new(150, 214, 110);
const YELLOW: Rgb = Rgb::new(226, 186, 64);
const ORANGE: Rgb = Rgb::new(220, 130, 50);
const BLOSSOM: Rgb = Rgb::new(240, 140, 190);
const WOOD: Rgb = Rgb::new(160, 104, 62);
const POT: Rgb = Rgb::new(196, 110, 70);

/// What is kept between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Which tree: the shape comes from it.
    pub seed: u64,
    /// Calm seconds lived so far.
    pub age_s: f64,
    /// Share of the leaves on the tree, 0..1.
    pub foliage: f32,
    /// How yellow the leaves are, 0..1.
    pub yellow: f32,
    /// Seconds of blossom left.
    pub bloom_s: f32,
}

impl Saved {
    fn new(seed: u64, demo: bool) -> Self {
        Saved {
            seed,
            age_s: if demo { ADULT_S } else { SAPLING * ADULT_S },
            foliage: 1.0,
            yellow: 0.0,
            bloom_s: 0.0,
        }
    }

    pub fn load(path: &Path) -> std::io::Result<Option<Saved>> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .map(Some)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes next to the file first, so a crash never leaves half a tree.
    pub fn store(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)
    }
}

/// Removes the saved tree; the next run plants a new one.
pub fn reset(state_dir: &Path) -> std::io::Result<bool> {
    match std::fs::remove_file(state_dir.join(FILE)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// One cell of the tree.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Mark {
    x: i32,
    y: i32,
    ch: char,
    leaf: bool,
    /// 0..1 of the way from the root.
    birth: f32,
    /// For a leaf: the birth of the wood it hangs on.
    anchor: f32,
    /// A leaf at the end of a branch (others show only near the growing tip).
    tip: bool,
    /// The order leaves fall in: a leaf stays while `rank < foliage`.
    rank: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Trunk,
    Left,
    Right,
    Twig,
}

#[derive(Debug, Clone, Copy)]
struct Branch {
    x: i32,
    y: i32,
    life: i32,
    kind: Kind,
    dist: i32,
}

/// The tree for an area of `w × h` cells, grown from `seed`.
fn grow(seed: u64, w: i32, h: i32) -> Vec<Mark> {
    let mut rng = Rng::new(seed);
    let mut marks: Vec<(Mark, i32)> = Vec::new();
    let base = h - 4;
    if base < 2 || w < 5 {
        return Vec::new();
    }
    let trunk_life = ((base as f32) * 0.5).max(2.0) as i32;
    let shoot_life = ((w as f32) / 6.0).clamp(3.0, 20.0) as i32;
    let mut stack = vec![Branch {
        x: w / 2,
        y: base + 1,
        life: trunk_life,
        kind: Kind::Trunk,
        dist: 0,
    }];
    let leaf = |rng: &mut Rng, marks: &mut Vec<(Mark, i32)>, x, y, dist, anchor, tip| {
        if x < 0 || y < 0 || x >= w || y > base {
            return;
        }
        let glyphs = ['&', '@', '*', '%', '&', '@'];
        let ch = glyphs[(rng.next_u64() % glyphs.len() as u64) as usize];
        let rank = rng.unit();
        marks.push((
            Mark {
                x,
                y,
                ch,
                leaf: true,
                birth: 0.0,
                anchor: anchor as f32,
                tip,
                rank,
            },
            dist,
        ));
    };
    while let Some(mut b) = stack.pop() {
        let start_life = b.life;
        while b.life > 0 {
            b.life -= 1;
            b.dist += 1;
            let r = rng.unit();
            let (dx, dy) = match b.kind {
                Kind::Trunk if b.dist < 3 => (0, -1),
                Kind::Trunk => (
                    if r < 0.2 {
                        -1
                    } else if r > 0.8 {
                        1
                    } else {
                        0
                    },
                    if rng.unit() < 0.85 { -1 } else { 0 },
                ),
                Kind::Left => (
                    if r < 0.85 { -1 } else { 0 },
                    if rng.unit() < 0.6 { -1 } else { 0 },
                ),
                Kind::Right => (
                    if r < 0.85 { 1 } else { 0 },
                    if rng.unit() < 0.6 { -1 } else { 0 },
                ),
                Kind::Twig => (
                    (rng.next_u64() % 3) as i32 - 1,
                    if rng.unit() < 0.6 { -1 } else { 0 },
                ),
            };
            let (dx, dy) = if (dx, dy) == (0, 0) {
                (0, -1)
            } else {
                (dx, dy)
            };
            b.x += dx;
            b.y += dy;
            if b.x < 1 || b.x >= w - 1 || b.y < 0 {
                break;
            }
            let ch = match (dx, dy) {
                (0, _) => '|',
                (_, 0) => '_',
                (d, _) if d < 0 => '\\',
                _ => '/',
            };
            let wood = Mark {
                x: b.x,
                y: b.y,
                ch,
                leaf: false,
                birth: 0.0,
                anchor: 0.0,
                tip: false,
                rank: 0.0,
            };
            marks.push((wood, b.dist));
            // A thick trunk near the ground: `||`.
            if b.kind == Kind::Trunk && b.dist < trunk_life * 2 / 3 && ch == '|' {
                marks.push((Mark { x: b.x + 1, ..wood }, b.dist));
            }
            match b.kind {
                Kind::Trunk => {
                    if b.dist > 2 && b.life < trunk_life * 2 / 3 && rng.unit() < 0.4 {
                        let kind = if rng.unit() < 0.5 {
                            Kind::Left
                        } else {
                            Kind::Right
                        };
                        let life = (shoot_life as f32 * (0.6 + 0.4 * rng.unit())) as i32;
                        stack.push(Branch { life, kind, ..b });
                    }
                }
                Kind::Left | Kind::Right => {
                    if b.life > 2 && rng.unit() < 0.18 {
                        let life = 2 + (rng.next_u64() % 3) as i32;
                        stack.push(Branch {
                            life,
                            kind: Kind::Twig,
                            ..b
                        });
                    }
                }
                Kind::Twig => {}
            }
            // Young leaves along the shoots, near the growing tip.
            if b.kind != Kind::Trunk && rng.unit() < 0.45 {
                let lx = b.x + (rng.next_u64() % 3) as i32 - 1;
                leaf(&mut rng, &mut marks, lx, b.y - 1, b.dist + 1, b.dist, false);
            }
        }
        // The end of a branch: a crown of leaves, wider for longer branches.
        if b.kind == Kind::Trunk {
            for kind in [Kind::Left, Kind::Right] {
                stack.push(Branch {
                    life: shoot_life,
                    kind,
                    ..b
                });
            }
        }
        let (rx, ry): (i32, i32) = match b.kind {
            Kind::Trunk => (5, 2),
            _ if start_life > 4 => (6, 2),
            _ => (3, 1),
        };
        for oy in -ry..=ry {
            for ox in -rx..=rx {
                let d = (ox as f32 / rx as f32).powi(2) + (oy as f32 / ry as f32).powi(2);
                if d <= 1.0 && rng.unit() < 0.95 - 0.35 * d {
                    let dist = b.dist + 1 + ox.abs() / 2 + oy.abs();
                    leaf(
                        &mut rng,
                        &mut marks,
                        b.x + ox,
                        b.y + oy - 1,
                        dist,
                        b.dist,
                        true,
                    );
                }
            }
        }
    }
    let max = marks.iter().map(|(_, d)| *d).max().unwrap_or(1).max(1) as f32;
    // One mark per cell: wood over leaves, the earliest of each.
    let mut by_cell: std::collections::HashMap<(i32, i32), Mark> = Default::default();
    for (mut m, d) in marks {
        m.birth = d as f32 / max;
        m.anchor /= max;
        by_cell
            .entry((m.x, m.y))
            .and_modify(|old| {
                if (!m.leaf && old.leaf) || (m.leaf == old.leaf && m.birth < old.birth) {
                    *old = m;
                }
            })
            .or_insert(m);
    }
    let mut out: Vec<Mark> = by_cell.into_values().collect();
    out.sort_by_key(|a| (a.y, a.x));
    out
}

/// A leaf on its way down, or one lying on the ground.
#[derive(Debug, Clone, Copy)]
struct Fallen {
    x: f32,
    y: f32,
    ch: char,
    /// Seconds on the ground; `None` while falling.
    lying: Option<f32>,
}

pub struct Bonsai {
    saved: Saved,
    path: Option<PathBuf>,
    notes: Vec<String>,
    calm_motion: bool,
    rng: Rng,
    /// The tree for the area it was last drawn in.
    tree: Vec<Mark>,
    size: (u16, u16),
    /// Foliage when last drawn: leaves between it and now fall.
    shown: f32,
    fallen: Vec<Fallen>,
    wilt: f32,
    bare: f32,
    alarm: f32,
    sway: f32,
    level: Level,
    /// Was critical or down, and has not blossomed for it yet.
    shaken: bool,
    calm_for: f32,
    since_save: f32,
    t: f32,
}

impl Bonsai {
    pub fn new(env: &SkinEnv) -> Self {
        let path = env.state_dir.as_ref().map(|d| d.join(FILE));
        let mut notes = Vec::new();
        let loaded = match &path {
            Some(p) => Saved::load(p).unwrap_or_else(|e| {
                notes.push(format!(
                    "cannot read {} ({e}), planting a new bonsai",
                    p.display()
                ));
                None
            }),
            None => None,
        };
        let saved = loaded.unwrap_or_else(|| Saved::new(env.seed, env.demo));
        Bonsai {
            shown: saved.foliage,
            saved,
            path,
            notes,
            calm_motion: env.calm_motion,
            rng: Rng::new(env.seed ^ 0xB0_5A1),
            tree: Vec::new(),
            size: (0, 0),
            fallen: Vec::new(),
            wilt: 0.0,
            bare: 0.0,
            alarm: 0.0,
            sway: 0.0,
            level: Level::Calm,
            shaken: false,
            calm_for: 0.0,
            since_save: 0.0,
            t: 0.0,
        }
    }

    /// 0..1: how grown up the tree is.
    pub fn age(&self) -> f32 {
        (self.saved.age_s / ADULT_S).clamp(0.0, 1.0) as f32
    }

    fn visible(&self, m: &Mark, age: f32) -> bool {
        if !m.leaf {
            return m.birth <= age;
        }
        m.anchor <= age && (m.tip || age - m.anchor < 0.25)
    }

    fn pot(&self, buf: &mut Buffer, area: Rect, color: Color) {
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        let pw = ((w as f32 * 0.42) as i32).clamp(6, 36).min(w);
        let x0 = (w - pw) / 2;
        let mut put = |x: i32, y: i32, ch: char| {
            if x >= 0
                && x < w
                && y >= 0
                && y < h
                && let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16))
            {
                cell.set_char(ch).set_fg(to_tui(color));
            }
        };
        let rim = h - 3;
        for k in 0..pw {
            let ch = match k {
                0 => '(',
                _ if k == pw - 1 => ')',
                _ => '=',
            };
            put(x0 + k, rim, ch);
        }
        for k in 1..pw - 1 {
            let ch = match k {
                1 => '\\',
                _ if k == pw - 2 => '/',
                _ => '_',
            };
            put(x0 + k, rim + 1, ch);
        }
        for x in [x0 + 3, x0 + pw - 5] {
            put(x, rim + 2, '|');
            put(x + 1, rim + 2, '|');
        }
    }
}

impl MoodWidget for Bonsai {
    fn name(&self) -> &'static str {
        "bonsai"
    }

    fn legend(&self, map: &ResolvedMapping) -> String {
        format!(
            "grows while calm · leaves fall on errors · wilts on {}",
            source_label(map.memory)
        )
    }

    fn update(&mut self, s: &Signals, dt: f32) {
        let dt = dt.clamp(0.0, 1.0);
        self.t += dt;
        let st = &mut self.saved;
        let down = s.level == Level::Down;
        match s.level {
            Level::Calm => st.age_s = (st.age_s + f64::from(dt)).min(ADULT_S),
            Level::Down => {
                st.age_s = (st.age_s - f64::from(dt) * DOWN_COST).max(SAPLING * ADULT_S / 2.0)
            }
            _ => {}
        }
        // Errors drop leaves and turn the rest yellow; calm grows them back.
        if down {
            st.foliage = (st.foliage - dt / 40.0).max(0.0);
        } else if s.errors > 0.01 {
            st.foliage = (st.foliage - dt * s.errors / 240.0).max(0.0);
            st.yellow = (st.yellow + dt * s.errors / 20.0).min(1.0);
        } else {
            if s.level == Level::Calm {
                st.foliage = (st.foliage + dt / REGROW_S).min(1.0);
            }
            st.yellow = (st.yellow - dt / GREEN_S).max(0.0);
        }
        // A steady recovery after real trouble: blossom.
        if s.level >= Level::Critical {
            self.shaken = true;
        }
        if s.level == Level::Calm {
            self.calm_for += dt;
        } else {
            self.calm_for = 0.0;
        }
        if self.shaken && self.calm_for >= RECOVERED_S {
            self.shaken = false;
            st.bloom_s = BLOOM_S;
        }
        st.bloom_s = (st.bloom_s - dt).max(0.0);

        ease(
            &mut self.wilt,
            smoothstep(0.85, 0.97, s.memory.value),
            0.5,
            dt,
        );
        ease(&mut self.bare, if down { 1.0 } else { 0.0 }, 0.8, dt);
        let alarm = if s.level >= Level::Alert { 1.0 } else { 0.0 };
        ease(&mut self.alarm, alarm, 2.0, dt);
        let music = s
            .music
            .filter(|_| s.level < Level::Alert && !self.calm_motion);
        let sway = music.map_or(0.0, |m| 0.5 * m.bass + 0.5 * m.kick);
        ease(&mut self.sway, sway, 6.0, dt);
        self.level = s.level;

        self.since_save += dt;
        if self.since_save >= SAVE_EVERY_S {
            self.save();
        }
        // Falling leaves land; lying ones fade away after a while.
        for f in &mut self.fallen {
            match &mut f.lying {
                Some(t) => *t += dt,
                None => {
                    f.y += dt * 2.0;
                    f.x += dt * 0.8 * (self.t * 2.0 + f.y).sin();
                }
            }
        }
        self.fallen.retain(|f| f.lying.is_none_or(|t| t < 600.0));
    }

    fn render(&mut self, buf: &mut Buffer, area: Rect, ctx: &RenderCtx<'_>) {
        if area.width < 5 || area.height < 3 {
            return;
        }
        if self.size != (area.width, area.height) {
            self.tree = grow(
                self.saved.seed,
                i32::from(area.width),
                i32::from(area.height),
            );
            self.size = (area.width, area.height);
            self.fallen.clear();
        }
        let paint = Paint::of(ctx.theme);
        let age = self.age();
        let foliage = self.saved.foliage * (1.0 - self.bare);
        let ground = f32::from(area.height - 1);
        // Leaves that just went fall to the ground.
        if foliage < self.shown - 1e-4 {
            for m in &self.tree {
                if m.leaf
                    && m.rank >= foliage
                    && m.rank < self.shown
                    && self.visible(m, age)
                    && self.fallen.len() < 40
                {
                    self.fallen.push(Fallen {
                        x: m.x as f32,
                        y: m.y as f32,
                        ch: if self.rng.unit() < 0.5 { ',' } else { '`' },
                        lying: None,
                    });
                }
            }
        }
        self.shown = foliage;
        for f in &mut self.fallen {
            if f.lying.is_none() && f.y >= ground {
                f.y = ground;
                f.lying = Some(0.0);
            }
        }

        let muted = ctx.theme.muted;
        let down = self.level == Level::Down;
        let wood_color = match &paint {
            Some(p) => Color::Rgb(WOOD.mix(p.muted, self.bare)),
            None if down => muted,
            None => ctx.theme.status(Level::Alert),
        };
        let blooming = self.saved.bloom_s > 0.0;
        let yellow = self.saved.yellow.max(self.wilt * 0.8);
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        let t = self.t;
        for m in &self.tree {
            if !self.visible(m, age) {
                continue;
            }
            let (mut x, mut y, mut ch) = (m.x, m.y, m.ch);
            let color = if m.leaf {
                if m.rank >= foliage {
                    continue;
                }
                // Wilting leaves droop; music sways the crown.
                if self.wilt > 0.3 && m.rank > 1.0 - self.wilt * 0.6 {
                    y += 1;
                }
                if self.sway > 0.05 {
                    x += ((t * 2.4 + m.y as f32 * 0.5).sin() * self.sway * 1.6).round() as i32;
                }
                let flower = blooming && m.rank < 0.3;
                if flower {
                    ch = if m.rank < 0.15 { '*' } else { 'o' };
                }
                match &paint {
                    Some(p) => {
                        let green = if m.rank < 0.5 { GREEN } else { GREEN_LIGHT };
                        let turned = if m.rank < 0.5 { YELLOW } else { ORANGE };
                        let base = if flower {
                            BLOSSOM
                        } else {
                            green.mix(turned, (yellow * 1.2 - m.rank * 0.3).clamp(0.0, 1.0))
                        };
                        let c = base.mix(p.status(Level::Critical), 0.2 * self.alarm);
                        Color::Rgb(p.bg.mix(c, 0.92))
                    }
                    None if flower => ctx.theme.status(Level::Critical),
                    None if yellow > 0.4 => ctx.theme.status(Level::Alert),
                    None => ctx.theme.status(Level::Calm),
                }
            } else {
                wood_color
            };
            if x < 0 || x >= w || y < 0 || y >= h - 3 {
                continue;
            }
            if let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16)) {
                cell.set_char(ch).set_fg(to_tui(color));
            }
        }
        let pot = match &paint {
            Some(p) => Color::Rgb(POT.mix(p.muted, self.bare * 0.6)),
            None => ctx.theme.status(Level::Alert),
        };
        if h >= 6 {
            self.pot(buf, area, pot);
        }
        for f in &self.fallen {
            let (x, y) = (f.x.round() as i32, f.y.round() as i32);
            if x < 0 || x >= w || y < 0 || y >= h {
                continue;
            }
            let color = match &paint {
                Some(p) => {
                    let fade = f.lying.map_or(1.0, |t| 1.0 - t / 600.0);
                    p.dim(YELLOW.mix(ORANGE, 0.4), 0.3 + 0.6 * fade)
                }
                None => ctx.theme.status(Level::Alert),
            };
            if let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16))
                && cell.symbol() == " "
            {
                cell.set_char(f.ch).set_fg(to_tui(color));
            }
        }
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    fn save(&mut self) {
        self.since_save = 0.0;
        if let Some(path) = &self.path
            && let Err(err) = self.saved.store(path)
        {
            tracing::warn!(%err, path = %path.display(), "cannot save the bonsai");
        }
    }
}

impl Drop for Bonsai {
    fn drop(&mut self) {
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{env, picture};
    use super::*;
    use eyemon_core::signals::Channel;

    fn signals(level: Level, errors: f32, memory: f32) -> Signals {
        Signals {
            memory: Channel {
                value: memory,
                nervous: false,
            },
            errors,
            level,
            ..Signals::default()
        }
    }

    fn adult() -> Bonsai {
        Bonsai::new(&SkinEnv {
            demo: true,
            ..env()
        })
    }

    /// `seconds` of `s` in steps of `dt`.
    fn live(b: &mut Bonsai, s: &Signals, seconds: f32, dt: f32) {
        for _ in 0..(seconds / dt) as usize {
            b.update(s, dt);
        }
    }

    fn leaves(pic: &str) -> usize {
        pic.chars().filter(|c| "&@*%o".contains(*c)).count()
    }

    #[test]
    fn calm() {
        let mut b = adult();
        live(&mut b, &signals(Level::Calm, 0.0, 0.5), 2.0, 0.1);
        insta::assert_snapshot!(picture(&mut b, 72, 22, 0.0));
    }

    #[test]
    fn alert() {
        let mut b = adult();
        picture(&mut b, 72, 22, 0.0);
        live(&mut b, &signals(Level::Alert, 0.5, 0.9), 120.0, 0.5);
        insta::assert_snapshot!(picture(&mut b, 72, 22, 0.0));
    }

    #[test]
    fn down() {
        let mut b = adult();
        picture(&mut b, 72, 22, 0.0);
        let s = signals(Level::Down, 1.0, 0.5);
        for _ in 0..200 {
            live(&mut b, &s, 0.5, 0.1);
            picture(&mut b, 72, 22, 0.0);
        }
        insta::assert_snapshot!(picture(&mut b, 72, 22, 0.0));
    }

    #[test]
    fn a_sapling_grows_while_calm() {
        let mut b = Bonsai::new(&env());
        let young = leaves(&picture(&mut b, 72, 22, 0.0)) + b.tree.len();
        let wood_young = picture(&mut b, 72, 22, 0.0)
            .chars()
            .filter(|c| "|/\\_".contains(*c))
            .count();
        live(
            &mut b,
            &signals(Level::Calm, 0.0, 0.3),
            ADULT_S as f32 + 10.0,
            1.0,
        );
        assert_eq!(b.age(), 1.0);
        let pic = picture(&mut b, 72, 22, 0.0);
        let wood_old = pic.chars().filter(|c| "|/\\_".contains(*c)).count();
        assert!(
            wood_old > wood_young * 2,
            "{wood_young} → {wood_old}\n{pic}"
        );
        assert!(young > 0);
    }

    #[test]
    fn errors_drop_leaves_and_calm_grows_them_back() {
        let mut b = adult();
        let full = leaves(&picture(&mut b, 72, 22, 0.0));
        live(&mut b, &signals(Level::Alert, 0.8, 0.3), 240.0, 1.0);
        let pic = picture(&mut b, 72, 22, 0.0);
        assert!(
            leaves(&pic) < full * 6 / 10,
            "{full} → {}\n{pic}",
            leaves(&pic)
        );
        assert!(b.saved.yellow > 0.9);
        assert!(!b.fallen.is_empty(), "leaves fall");
        live(&mut b, &signals(Level::Calm, 0.0, 0.3), REGROW_S, 1.0);
        assert!(leaves(&picture(&mut b, 72, 22, 0.0)) > full * 9 / 10);
        assert!(b.saved.yellow < 0.01);
    }

    #[test]
    fn it_blossoms_after_a_steady_recovery() {
        let mut b = adult();
        live(&mut b, &signals(Level::Critical, 0.0, 0.3), 30.0, 1.0);
        live(
            &mut b,
            &signals(Level::Calm, 0.0, 0.3),
            RECOVERED_S - 10.0,
            1.0,
        );
        assert_eq!(b.saved.bloom_s, 0.0, "not yet");
        live(&mut b, &signals(Level::Calm, 0.0, 0.3), 20.0, 1.0);
        assert!(b.saved.bloom_s > BLOOM_S - 20.0);
        let pic = picture(&mut b, 72, 22, 0.0);
        assert!(pic.contains('o'), "{pic}");
        live(&mut b, &signals(Level::Calm, 0.0, 0.3), BLOOM_S + 1.0, 1.0);
        assert_eq!(b.saved.bloom_s, 0.0);
    }

    #[test]
    fn down_is_bare_but_never_dead() {
        let mut b = adult();
        live(&mut b, &signals(Level::Down, 0.0, 0.3), 86_400.0, 1.0);
        assert_eq!(b.saved.foliage, 0.0);
        assert!(b.age() > 0.6, "lost a little age: {}", b.age());
        assert_eq!(leaves(&picture(&mut b, 72, 22, 0.0)), 0);
    }

    #[test]
    fn the_tree_is_kept_between_runs() {
        let dir = tempfile::tempdir().unwrap();
        let env = SkinEnv {
            state_dir: Some(dir.path().to_owned()),
            ..env()
        };
        let mut b = Bonsai::new(&env);
        live(&mut b, &signals(Level::Alert, 0.5, 0.3), 30.0, 1.0);
        let before = b.saved.clone();
        drop(b);
        let again = Bonsai::new(&SkinEnv {
            seed: 99,
            ..env.clone()
        });
        assert_eq!(again.saved, before, "same tree, not a new seed");
        assert!(again.take_notes_for_test().is_empty());
        drop(again);

        assert!(reset(dir.path()).unwrap());
        assert!(!reset(dir.path()).unwrap());
        let fresh = Bonsai::new(&SkinEnv { seed: 99, ..env });
        assert_eq!(fresh.saved.seed, 99);
    }

    #[test]
    fn a_broken_file_plants_a_new_tree_with_a_note() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "seed = \"x\"").unwrap();
        let mut b = Bonsai::new(&SkinEnv {
            state_dir: Some(dir.path().to_owned()),
            ..env()
        });
        let notes = b.take_notes();
        assert!(notes[0].contains("planting a new bonsai"), "{notes:?}");
    }

    #[test]
    fn the_same_seed_grows_the_same_tree() {
        assert_eq!(grow(5, 60, 20), grow(5, 60, 20));
        assert_ne!(grow(5, 60, 20), grow(6, 60, 20));
    }

    impl Bonsai {
        fn take_notes_for_test(&self) -> Vec<String> {
            self.notes.clone()
        }
    }
}
