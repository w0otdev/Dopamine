mod dust;
mod glass;
mod matrix;

use crate::model::Category;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Sense, Vec2};
use std::sync::Arc;

pub const BAR_COLS: usize = 103;
pub const BAR_ROWS: usize = 22;
const MIN_HIT_WIDTH: f32 = 4.0;
const HOVER_WIDTH: f32 = 36.0;
const END_RADIUS: f32 = 14.0;
const LIGHT_UP_TIME: f32 = 0.42;

#[derive(Clone, Debug)]
struct SparkParticle {
    pos: Pos2,
    vel: Vec2,
    life: f32,
    max_life: f32,
    size: f32,
    phase: f32,
    color: Color32,
}

#[derive(Clone, PartialEq)]
struct BarMeshKey {
    rect_bits: [u32; 4],
    ppp_bits: u32,
    total_bytes: u64,
    used_bytes_bits: u64,
    display_bytes_bits: [u64; 9],
    highlights_bits: [u32; 9],
    magnification_bits: [u32; 9],
    light_up_bits: [u32; 9],
    hovered_cat: Option<Category>,
    pointer_bits: Option<[u32; 2]>,
}

pub struct StorageBarState {
    glass: glass::GlassRim,
    pub display_bytes: [f64; 9],
    highlights: [f32; 9],
    magnification: [f32; 9],
    light_up: [f32; 9],
    waves: [Option<dust::Dissolve>; 9],
    particles: Vec<SparkParticle>,
    mesh_buf: Arc<egui::Mesh>,
    cached_state: Option<(BarMeshKey, [[f32; 4]; 9])>,
    rng_state: u64,
    scan_tail: f32,
    was_scanning: bool,
}

impl Default for StorageBarState {
    fn default() -> Self {
        Self {
            glass: glass::GlassRim::default(),
            display_bytes: [0.0; 9],
            highlights: [0.0; 9],
            magnification: [0.0; 9],
            light_up: [0.0; 9],
            waves: [None; 9],
            particles: Vec::new(),
            mesh_buf: Arc::new(egui::Mesh::default()),
            cached_state: None,
            rng_state: 0x9E37_79B9_7F4A_7C15,
            scan_tail: 0.0,
            was_scanning: false,
        }
    }
}

impl StorageBarState {
    pub fn destroy_gl(&self, gl: &eframe::glow::Context) {
        self.glass.destroy(gl);
    }

    pub fn has_active_effects(&self) -> bool {
        !self.particles.is_empty() || self.scan_tail > 0.0 || self.dissolving_category().is_some()
    }

    pub fn highlight(&self, cat: Category) -> f32 {
        self.highlights[cat.index()]
    }

    // One animation drives both the legend and the corresponding panel.
    pub fn focus(&self, cat: Category) -> f32 {
        let others = self.highlights.iter().sum::<f32>() - self.highlight(cat);
        1.0 - 0.75 * others.clamp(0.0, 1.0)
    }

    pub fn step_animations(
        &mut self,
        target_bytes: &[u64; 9],
        highlights: [f32; 9],
        magnification: [f32; 9],
        is_scanning: bool,
        dt: f32,
    ) -> bool {
        let dt = dt.clamp(0.001, 0.05);
        let rate = 1.0 - (-11.0 * dt).exp();
        self.highlights = highlights;
        self.magnification = magnification;
        let mut animating = false;

        if self.was_scanning && !is_scanning {
            self.scan_tail = 0.35;
        }
        self.was_scanning = is_scanning;

        if self.scan_tail > 0.0 {
            self.scan_tail = (self.scan_tail - dt).max(0.0);
            animating = true;
        }

        for i in 0..9 {
            if target_bytes[i] > 0 && self.display_bytes[i] == 0.0 {
                self.light_up[i] = LIGHT_UP_TIME;
            }
            if self.light_up[i] > 0.0 {
                self.light_up[i] = (self.light_up[i] - dt).max(0.0);
                animating = true;
            }
            if self.waves[i].is_none() {
                let target = target_bytes[i] as f64;
                let diff = target - self.display_bytes[i];
                if diff.abs() > 500_000.0 {
                    self.display_bytes[i] += diff * rate as f64;
                    animating = true;
                } else {
                    self.display_bytes[i] = target;
                }
            }
        }

        self.step_dust(dt);
        animating || self.has_active_effects()
    }

    fn next_rand(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        ((x >> 40) as f32) / ((1u32 << 24) as f32)
    }

    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        total_bytes: u64,
        used_bytes: f64,
        is_scanning: bool,
        clearing_cat: Option<Category>,
        time: f64,
    ) -> (Option<Category>, Option<Category>) {
        let ppp = ui.ctx().pixels_per_point();
        // Align the track and LEDs to pixels. Storage boundaries can split a pixel.
        let left = (rect.left() * ppp).round();
        let top = (rect.top() * ppp).round();
        let width = (rect.right() * ppp).round() - left;
        let height = (rect.bottom() * ppp).round() - top;
        let step_x = width / BAR_COLS as f32;
        let step_y = height / BAR_ROWS as f32;
        let side = (step_x.min(step_y) * 0.54).round().max(1.0);
        let column_px = |col: f32| col / BAR_COLS as f32 * width;
        let column_x = |col: f32| (left + column_px(col)) / ppp;
        let dot_rect = |row: usize, col: usize| {
            let x = (left + (col as f32 + 0.5) * step_x - side * 0.5).round();
            let y = (top + (row as f32 + 0.5) * step_y - side * 0.5).round();
            Rect::from_min_size(pos2(x / ppp, y / ppp), Vec2::splat(side / ppp))
        };
        let frame =
            Rect::from_min_size(pos2(left / ppp, top / ppp), vec2(width / ppp, height / ppp));
        // The volume measurement sets the used/free boundary even when scanned
        // file sizes differ from the space allocated on disk.
        let categorized = self.display_bytes.iter().sum::<f64>();
        let scale = used_bytes / categorized.max(1.0);
        let mut spans = matrix::disk_spans(&self.display_bytes.map(|n| n * scale), total_bytes);
        let used_cols = matrix::magnify(&mut spans, self.magnification, HOVER_WIDTH * ppp / step_x);
        let filled = frame.with_max_x(column_x(used_cols));
        let radius = END_RADIUS
            .min(0.5 * frame.height())
            .min(0.5 * filled.width());
        let hits = matrix::hit_spans(&spans, used_cols, MIN_HIT_WIDTH * ppp / step_x);
        let hit = ui.interact(frame, ui.id().with("storage_bar_hit"), Sense::click());
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let category_at = |pos: Pos2| {
            if used_cols <= 0.0
                || !filled.contains(pos)
                || filled.shrink(radius).distance_sq_to_pos(pos) > radius * radius
            {
                return None;
            }
            matrix::ORDER.into_iter().find(|cat| {
                let (start, end) = hits[cat.index()];
                end > start
                    && pos.x >= column_x(start)
                    && (pos.x < column_x(end) || end == used_cols)
            })
        };
        let hovered_cat = pointer.and_then(category_at);
        let interactive = !is_scanning && clearing_cat.is_none();
        if hovered_cat.is_some() && interactive {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let clicked_cat = if interactive && hit.clicked() {
            hit.interact_pointer_pos().and_then(category_at)
        } else {
            None
        };

        let dynamic_anim = is_scanning
            || self.scan_tail > 0.0
            || clearing_cat.is_some()
            || self.dissolving_category().is_some()
            || self.light_up.iter().any(|&v| v > 0.0)
            || self
                .highlights
                .iter()
                .any(|&h| h > 0.0 && h < 1.0);

        let active_hover_pos = if interactive {
            hovered_cat.and(pointer)
        } else {
            None
        };
        let key = BarMeshKey {
            rect_bits: [
                frame.min.x.to_bits(),
                frame.min.y.to_bits(),
                frame.max.x.to_bits(),
                frame.max.y.to_bits(),
            ],
            ppp_bits: ppp.to_bits(),
            total_bytes,
            used_bytes_bits: used_bytes.to_bits(),
            display_bytes_bits: self.display_bytes.map(f64::to_bits),
            highlights_bits: self.highlights.map(f32::to_bits),
            magnification_bits: self.magnification.map(f32::to_bits),
            light_up_bits: self.light_up.map(f32::to_bits),
            hovered_cat,
            pointer_bits: active_hover_pos.map(|p| [p.x.to_bits(), p.y.to_bits()]),
        };

        if !dynamic_anim {
            if let Some((cached_key, cached_bands)) = &self.cached_state {
                if *cached_key == key {
                    ui.painter().add(egui::Shape::Mesh(Arc::clone(&self.mesh_buf)));
                    self.glass.paint(
                        ui,
                        frame,
                        pointer,
                        *cached_bands,
                        radius,
                        self.dust_emitters(frame),
                    );
                    return (hovered_cat, clicked_cat);
                }
            }
        }

        let mut mesh_buf = std::mem::take(&mut self.mesh_buf);
        let grid = Arc::make_mut(&mut mesh_buf);
        grid.vertices.clear();
        grid.indices.clear();
        let expected_rects = BAR_ROWS * BAR_COLS + 10;
        if grid.vertices.capacity() < expected_rects * 4 {
            grid.vertices.reserve(expected_rects * 4 - grid.vertices.len());
        }
        if grid.indices.capacity() < expected_rects * 6 {
            grid.indices.reserve(expected_rects * 6 - grid.indices.len());
        }

        let mut bands = [[0.0; 4]; 9];
        let empty_backing = Color32::from_rgb(0x12, 0x13, 0x16);
        let empty_dot = Color32::from_rgb(0x25, 0x27, 0x2B);
        if used_cols < BAR_COLS as f32 {
            let free = frame.with_min_x(filled.right());
            grid.add_colored_rect(free, empty_backing);
            for row in 0..BAR_ROWS {
                for col in used_cols.floor() as usize..BAR_COLS {
                    let dot = dot_rect(row, col).intersect(free);
                    if dot.is_positive() {
                        grid.add_colored_rect(dot, empty_dot);
                    }
                }
            }
        }

        let time = time as f32;
        let scan = if is_scanning {
            1.0
        } else {
            self.scan_tail / 0.35
        };
        let sweep = (time * 48.0) % (used_cols + 12.0);
        for (band, cat) in bands.iter_mut().zip(matrix::ORDER) {
            let i = cat.index();
            let (start, end) = spans[i];
            if end <= start {
                continue;
            }
            let block = frame.with_min_x(column_x(start)).with_max_x(column_x(end));
            let style = matrix::Phosphor::for_category(cat);
            let focus = self.focus(cat);
            let highlight = self.highlight(cat);
            let age = 1.0 - self.light_up[i] / LIGHT_UP_TIME;
            let flash = 6.75 * age * (1.0 - age).powi(2);
            let strength = focus * (1.0 + 0.38 * flash) + 0.22 * highlight;
            let emitter = style.emitter;
            let backing = empty_backing
                .blend(style.backing.gamma_multiply(focus))
                .blend(emitter.gamma_multiply(0.14 * highlight));
            let edge = self.waves[i].map_or(1.0, dust::Dissolve::edge_strength);
            let emission = strength * edge / 255.0;
            *band = [
                emitter.r() as f32 * emission,
                emitter.g() as f32 * emission,
                emitter.b() as f32 * emission,
                column_px(end),
            ];
            grid.add_colored_rect(block, backing);

            let hover = active_hover_pos.filter(|_| hovered_cat == Some(cat));
            let clearing = clearing_cat == Some(cat) && self.waves[i].is_none();
            let hover_motion = 4.0 * highlight * (1.0 - highlight);
            let pulse_amp = scan
                .max(if clearing || self.waves[i].is_some() { 1.0 } else { 0.0 })
                .max(self.light_up[i] / LIGHT_UP_TIME)
                .max(hover_motion);
            let columns = matrix::dot_columns((start, end));
            for row in 0..BAR_ROWS {
                for (local, col) in columns.clone().enumerate() {
                    let dot = dot_rect(row, col).intersect(block);
                    if !dot.is_positive() {
                        continue;
                    }
                    let fraction = (col as f32 + 0.5 - start) / (end - start);
                    let mut intensity = style.intensity(row, col, fraction, i, time, pulse_amp)
                        + 0.16 * highlight
                        + 0.08 * flash;
                    let sparkle = lattice_hash(col as i32, row as i32, i as u32 + 47);
                    let mut white = ((sparkle - 0.91) / 0.09).max(0.0) * 0.78;
                    intensity = intensity.max((sparkle - 0.988) * 70.0);
                    if let Some(pos) = hover {
                        let glow = (1.0 - pos.distance(dot.center()) / 42.0).max(0.0).powi(2)
                            * self.magnification[i];
                        white += glow * 0.42;
                        intensity += glow * 0.38;
                    }
                    if scan > 0.0 {
                        let distance = sweep - col as f32;
                        if (0.0..12.0).contains(&distance) {
                            let ripple = 0.6 + 0.4 * (time * 9.5 - row as f32 * 0.45).sin();
                            let curtain = (1.0 - distance / 12.0) * ripple * scan;
                            white += curtain * 0.82;
                            intensity += curtain * 0.48;
                        }
                    } else if clearing {
                        let phase = time * 5.5 + row as f32 * 0.55 - col as f32 * 0.32;
                        let glow = (0.5 + 0.5 * phase.cos()).powi(4);
                        white += glow * 0.35;
                        intensity += glow * 0.35;
                    }

                    let light =
                        blend_white(emitter, white).gamma_multiply((intensity * strength).min(1.0));
                    let lit = backing.blend(light);
                    let color = self.dissolve_dot(cat, row, local, dot, lit, empty_dot);
                    grid.add_colored_rect(dot, color);
                }
            }
        }

        self.mesh_buf = mesh_buf;
        self.cached_state = if dynamic_anim { None } else { Some((key, bands)) };
        ui.painter().add(egui::Shape::Mesh(Arc::clone(&self.mesh_buf)));
        self.glass
            .paint(ui, frame, pointer, bands, radius, self.dust_emitters(frame));
        (hovered_cat, clicked_cat)
    }
}

pub fn compute_segment_spans(
    display_bytes: &[f64; 9],
    total_bytes: u64,
    total_cols: usize,
) -> [(f32, f32); 9] {
    // Keep the running byte count in f64. Only the final coordinates use f32.
    let mut cursor = 0.0;
    let mut cumulative = 0.0_f64;
    display_bytes.map(|bytes| {
        let start = cursor;
        cumulative += bytes;
        if total_bytes > 0 {
            cursor = ((cumulative / total_bytes as f64).min(1.0) * total_cols as f64) as f32;
        }
        (start, cursor)
    })
}

fn lattice_hash(x: i32, y: i32, seed: u32) -> f32 {
    let h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263))
        .wrapping_add(seed.wrapping_mul(1442695041));
    let mixed = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (mixed & 0xFF) as f32 / 255.0
}

fn blend_white(c: Color32, amt: f32) -> Color32 {
    let a = amt.clamp(0.0, 1.0);
    let r = c.r() as f32 + (255.0 - c.r() as f32) * a;
    let g = c.g() as f32 + (255.0 - c.g() as f32) * a;
    let b = c.b() as f32 + (255.0 - c.b() as f32) * a;
    Color32::from_rgb(r as u8, g as u8, b as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_contiguous_and_bounded() {
        let bytes = [50e9, 36e9, 58e9, 44e9, 41e9, 12e9, 34e9, 46e9, 31e9];
        let total = 512_000_000_000_u64;
        let spans = compute_segment_spans(&bytes, total, BAR_COLS);
        let mut prev_end = 0.0;
        for ((start, end), bytes) in spans.into_iter().zip(bytes) {
            assert_eq!(start, prev_end);
            let expected = bytes / total as f64 * BAR_COLS as f64;
            assert!(((end - start) as f64 - expected).abs() < 1e-5);
            assert!(end <= BAR_COLS as f32);
            prev_end = end;
        }
        let used = bytes.iter().sum::<f64>() / total as f64;
        assert_eq!(prev_end, (used * BAR_COLS as f64) as f32);
    }

    #[test]
    fn narrow_categories_keep_their_byte_shares_and_separate_hit_targets() {
        let bytes = [28e9, 25e9, 3.5e9, 800e6, 3e9, 1e6, 42.5e9, 200e6, 0.0];
        let total = 337_000_000_000;
        let spans = matrix::disk_spans(&bytes, total);
        let used = spans[Category::SystemData.index()].1;
        let min_hit = MIN_HIT_WIDTH * BAR_COLS as f32 / 672.0;
        let hits = matrix::hit_spans(&spans, used, min_hit);

        for (i, (start, end)) in spans.into_iter().enumerate() {
            let (left, right) = hits[i];
            let expected = bytes[i] / total as f64 * BAR_COLS as f64;
            assert!(((end - start) as f64 - expected).abs() < 1e-5);
            if bytes[i] == 0.0 {
                assert_eq!(left, right);
            } else {
                assert!(right - left >= min_hit - 1e-5);
                assert!(right <= used);
            }
        }
    }

    #[test]
    fn particles_expire_after_max_life() {
        let mut bar = StorageBarState::default();
        assert_eq!(bar.particles.capacity(), 0);
        bar.spawn_edge_sparks(200.0, 100.0, 180.0, Category::Caches.color(), 12);
        assert_eq!(bar.particles.len(), 12);
        let target = [0u64; 9];
        for _ in 0..30 {
            bar.step_animations(&target, [0.0; 9], [0.0; 9], false, 0.04);
        }
        assert!(!bar.has_active_effects());
        assert_eq!(bar.particles.capacity(), 0);
    }
}
