use super::{blend_white, lattice_hash, matrix, SparkParticle, StorageBarState, BAR_ROWS};
use crate::icons::category_color;
use crate::model::Category;
use eframe::egui::{pos2, vec2, Color32, Rect};

const COLLAPSE: f32 = 0.24;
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
            duration: 0.48 + (cells as f32).sqrt().min(18.0) * 0.024,
        }
    }

    fn collapse(self) -> f32 {
        ease((self.elapsed - self.duration) / COLLAPSE)
    }

    fn bytes(self, fraction: f32) -> f64 {
        self.from - (self.from - self.to) * fraction as f64
    }

    pub(super) fn sweep_phase(self) -> f32 {
        (self.elapsed / self.duration).clamp(0.0, 1.0)
    }

    // Follow the local LED coordinates, even as earlier segments close up.
    fn release_time(self, row: usize, col: usize, seed: usize) -> Option<f32> {
        let distance = self.width.checked_sub(col + 1)?;
        // Scatter small releases across the height, even if only four dots detach.
        let rank = distance * BAR_ROWS + (row * 5 + 3 * distance) % BAR_ROWS;
        if rank >= self.cells {
            return None;
        }
        // Follow the rising brush in the glass shader, with a slight stagger.
        let x = (col as f32 + 0.5) / self.width as f32;
        let y = (row as f32 + 0.5) / BAR_ROWS as f32;
        let jitter = lattice_hash(col as i32, row as i32, seed as u32) - 0.5;
        Some((0.88 - 0.76 * y + 0.08 * (0.5 - x) + 0.05 * jitter) * self.duration)
    }

    pub(super) fn edge_strength(self) -> f32 {
        let remaining = (self.to / self.from).sqrt() as f32;
        let restore = if self.to > 0.0 { self.collapse() } else { 0.0 };
        let dim = ease(self.sweep_phase()) * (1.0 - restore);
        1.0 - (1.0 - remaining) * dim
    }
}

impl StorageBarState {
    pub fn reset_cleanup(&mut self) {
        self.scan_phase = 0.0;
        self.scan_tail = 0.0;
        self.magnification = [0.0; 9];
        self.light_up = [0.0; 9];
        self.waves = [None; 9];
        self.particles.clear();
        self.particles.shrink_to_fit();
    }

    pub fn begin_cleanup(&mut self, initial: [u64; 9]) {
        self.reset_cleanup();
        self.display_bytes = initial.map(|n| n as f64);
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

    // Emit in panel space. A narrow category can fall entirely between LED centres.
    pub(super) fn emit_released_dots(
        &mut self,
        cat: Category,
        wave: Dissolve,
        block: Rect,
    ) {
        if wave.elapsed <= 0.0 || wave.previous >= wave.duration {
            return;
        }
        let row_height = block.height() / BAR_ROWS as f32;
        let fragments = if wave.cells > 140 { 2 } else { 5 };
        let active_columns = wave.cells.div_ceil(BAR_ROWS);
        for col in wave.width - active_columns..wave.width {
            let x = block.left() + block.width() * (col as f32 + 0.5) / wave.width as f32;
            for row in 0..BAR_ROWS {
                let Some(release) = wave.release_time(row, col, cat.index()) else {
                    continue;
                };
                if wave.previous < release && release <= wave.elapsed {
                    let top = block.top() + (row as f32 + 0.25) * row_height;
                    self.spawn_edge_sparks(
                        x,
                        top,
                        top + row_height * 0.5,
                        category_color(cat),
                        fragments,
                    );
                }
            }
        }
    }

    pub(super) fn dissolve_dot(
        &self,
        cat: Category,
        row: usize,
        col: usize,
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
        let linear = eframe::egui::Rgba::from(color);
        let emission = [linear.r(), linear.g(), linear.b()];
        for _ in 0..count.min(MAX_PARTICLES.saturating_sub(self.particles.len())) {
            let pos = pos2(
                x + (self.next_rand() - 0.5) * 2.0,
                y_top + self.next_rand() * (y_bot - y_top),
            );
            let vel = vec2(
                20.0 + 92.0 * self.next_rand(),
                -20.0 - 65.0 * self.next_rand(),
            );
            let max_life = 0.46 + 0.46 * self.next_rand();
            let size = 1.2 + 1.65 * self.next_rand();
            let phase = self.next_rand() * std::f32::consts::TAU;
            self.particles.push(SparkParticle {
                pos,
                vel,
                life: 0.0,
                max_life,
                size,
                phase,
                emission,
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
            dust.push([
                pos.x,
                pos.y,
                p.size * (1.0 - 0.65 * t),
                power * (2.8 + 2.2 * hot),
                p.emission[0],
                p.emission[1],
                p.emission[2],
                hot,
            ]);
        }
        dust
    }
}
