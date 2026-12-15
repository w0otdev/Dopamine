use super::{blend_white, lattice_hash, matrix, SparkParticle, StorageBarState, BAR_ROWS};
use crate::icons::category_color;
use crate::model::Category;
use eframe::egui::{pos2, vec2, Color32, Rect};

const COLLAPSE: f32 = 0.18;
const MAX_PARTICLES: usize = 1200;

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy)]
pub(super) struct Dissolve {
    from: f64,
    to: f64,
    width: usize,
    cells: usize,
    columns_lost: usize,
    elapsed: f32,
    previous: f32,
    duration: f32,
}

impl Dissolve {
    fn new(from: f64, to: f64, width: usize, remaining: usize, delay: f32) -> Self {
        let columns_lost = width.saturating_sub(remaining);
        // A small cleanup can change the byte count without crossing a column boundary.
        // In that case shed a few dots and let the surviving segment settle back in.
        let cells = if columns_lost > 0 {
            columns_lost * BAR_ROWS
        } else {
            let fraction = (from - to) / from;
            ((fraction * (width * BAR_ROWS) as f64).ceil() as usize)
                .max(4)
                .min(width * BAR_ROWS)
        };
        Self {
            from,
            to,
            width,
            cells,
            columns_lost,
            elapsed: -delay,
            previous: -delay,
            duration: 0.34 + (cells as f32).sqrt().min(18.0) * 0.028,
        }
    }

    fn collapse(self) -> f32 {
        ease((self.elapsed - self.duration) / COLLAPSE)
    }

    fn bytes(self, fraction: f32) -> f64 {
        self.from - (self.from - self.to) * fraction as f64
    }

    // Follow the local LED coordinates, even as earlier segments close up.
    fn release_time(self, row: usize, col: usize, seed: usize) -> Option<f32> {
        let distance = self.width.checked_sub(col + 1)?;
        let rank = distance * BAR_ROWS + (row + 3 * distance) % BAR_ROWS;
        if rank >= self.cells {
            return None;
        }
        let jitter = lattice_hash(col as i32, row as i32, seed as u32);
        let order = (rank as f32 + jitter * 0.85) / self.cells as f32;
        Some(0.08 + order * (self.duration - 0.15))
    }

    pub(super) fn edge_strength(self) -> f32 {
        if self.columns_lost == 0 {
            1.0
        } else {
            1.0 - ease(self.elapsed / self.duration)
        }
    }
}

impl StorageBarState {
    pub fn reset_cleanup(&mut self) {
        self.magnification = [0.0; 9];
        self.light_up = [0.0; 9];
        self.waves = [None; 9];
        self.particles.clear();
        self.particles.shrink_to_fit();
    }

    pub fn begin_cleanup(&mut self, initial: [u64; 9]) {
        self.reset_cleanup();
        self.display_bytes = initial.map(|n| n as f64);
        self.scan_tail = 0.0;
        self.was_scanning = false;
    }

    pub fn visible_bytes(&self, cat: Category) -> f64 {
        let i = cat.index();
        match self.waves[i] {
            Some(wave) => wave.bytes(ease(wave.elapsed / wave.duration)),
            None => self.display_bytes[i],
        }
    }

    pub fn released_bytes(&self, initial: &[u64; 9]) -> f64 {
        Category::ALL
            .into_iter()
            .map(|cat| (initial[cat.index()] as f64 - self.visible_bytes(cat)).max(0.0))
            .sum()
    }

    pub fn release_strength(&self, cat: Category) -> f32 {
        self.waves[cat.index()].map_or(0.0, |wave| {
            ease(wave.elapsed / 0.09) * (1.0 - wave.collapse())
        })
    }

    pub fn dissolving_category(&self) -> Option<Category> {
        matrix::ORDER
            .into_iter()
            .rev()
            .find(|cat| self.waves[cat.index()].is_some())
    }

    pub fn animate_cleanup(&mut self, target: &[u64; 9], total_bytes: u64, dt: f32) {
        let mut changed = false;
        for (i, slot) in self.waves.iter_mut().enumerate() {
            if let Some(wave) = slot {
                wave.previous = wave.elapsed;
                wave.elapsed += dt;
                self.display_bytes[i] = wave.bytes(wave.collapse());
                if wave.elapsed >= wave.duration + COLLAPSE {
                    self.display_bytes[i] = wave.to;
                    *slot = None;
                }
            }
            changed |= slot.is_none() && self.display_bytes[i] > target[i] as f64;
        }
        if !changed {
            return;
        }

        // A worker update can release several categories at once. Start at the
        // right so each gets a distinct departure before its neighbours shift.
        let before = matrix::disk_spans(&self.display_bytes, total_bytes);
        let after = matrix::disk_spans(&target.map(|bytes| bytes as f64), total_bytes);
        let mut delay = 0.0;
        for cat in matrix::ORDER.into_iter().rev() {
            let i = cat.index();
            let from = self.display_bytes[i];
            let to = target[i] as f64;
            if self.waves[i].is_some() || from <= to {
                continue;
            }
            let width = matrix::dot_columns(before[i]).len();
            if width == 0 {
                self.display_bytes[i] = to;
                continue;
            }
            let remaining = matrix::dot_columns(after[i]).len();
            self.waves[i] = Some(Dissolve::new(from, to, width, remaining, delay));
            delay += 0.145;
        }
    }

    pub(super) fn dissolve_dot(
        &mut self,
        cat: Category,
        row: usize,
        col: usize,
        dot: Rect,
        lit: Color32,
        empty: Color32,
    ) -> Color32 {
        let Some(wave) = self.waves[cat.index()] else {
            return lit;
        };
        let Some(release) = wave.release_time(row, col, cat.index()) else {
            return lit;
        };
        let age = wave.elapsed - release;
        if age < 0.0 {
            let heat = ease(1.0 + age / 0.09);
            return lit.blend(blend_white(category_color(cat), 0.6).gamma_multiply(heat));
        }
        // Cross each release time once, independent of repaint rate.
        if wave.previous < release {
            let fragments = if wave.cells > 140 { 2 } else { 5 };
            self.spawn_edge_sparks(
                dot.center().x,
                dot.top(),
                dot.bottom(),
                category_color(cat),
                fragments,
            );
        }
        let restore = if wave.columns_lost == 0 {
            wave.collapse()
        } else {
            0.0
        };
        let fade = ease(age / 0.055) * (1.0 - restore);
        let hot = blend_white(category_color(cat), 0.6);
        let cooling = lit.blend(hot.gamma_multiply(1.0 - ease(age / 0.06)));
        cooling.blend(empty.gamma_multiply(fade))
    }

    pub fn spawn_edge_sparks(
        &mut self,
        x: f32,
        y_top: f32,
        y_bot: f32,
        color: Color32,
        count: usize,
    ) {
        for _ in 0..count.min(MAX_PARTICLES.saturating_sub(self.particles.len())) {
            let pos = pos2(
                x + (self.next_rand() - 0.5) * 2.0,
                y_top + self.next_rand() * (y_bot - y_top),
            );
            let vel = vec2(
                14.0 + 68.0 * self.next_rand(),
                -9.0 - 54.0 * self.next_rand(),
            );
            let max_life = 0.42 + 0.52 * self.next_rand();
            let size = 0.85 + 1.55 * self.next_rand();
            let phase = self.next_rand() * std::f32::consts::TAU;
            self.particles.push(SparkParticle {
                pos,
                vel,
                life: 0.0,
                max_life,
                size,
                phase,
                color,
            });
        }
    }

    pub(super) fn step_dust(&mut self, dt: f32) {
        if self.particles.is_empty() {
            return;
        }
        let drag = (-1.8 * dt).exp();
        self.particles.retain_mut(|p| {
            p.life += dt;
            let curl = (p.life * 9.0 + p.phase + p.pos.y * 0.036).sin();
            p.vel.x = (p.vel.x + (18.0 + 88.0 * curl) * dt) * drag;
            p.vel.y -= (16.0 + 25.0 * curl) * dt;
            p.pos += p.vel * dt;
            p.life < p.max_life
        });
        if self.particles.is_empty() {
            self.particles.shrink_to_fit();
        }
    }

    // A pair of vec4s per particle: centre and diameter in points, power,
    // linear emission colour and the initial white-hot fraction.
    pub(super) fn dust_emitters(&self, rect: Rect) -> Vec<[f32; 8]> {
        if self.particles.is_empty() {
            return Vec::new();
        }
        let mut dust = Vec::with_capacity(self.particles.len());
        for p in &self.particles {
            let t = p.life / p.max_life;
            let pos = p.pos - rect.min;
            let edge = ease((pos.y + 14.0) / 17.0) * ease((rect.width() - pos.x + 12.0) / 16.0);
            let power = (1.0 - ease(t)) * edge;
            if power < 0.01 {
                continue;
            }
            let hot = 1.0 - ease(t * 3.5);
            let color = eframe::egui::Rgba::from(p.color);
            dust.push([
                pos.x,
                pos.y,
                p.size * (1.0 - 0.65 * t),
                power * (2.8 + 2.2 * hot),
                color.r(),
                color.g(),
                color.b(),
                hot,
            ]);
        }
        dust
    }
}
