mod dust;
mod glass;
mod matrix;

pub(crate) use matrix::Phosphor;

use crate::glass_ui::color_to_linear_unpremul;
use crate::model::Category;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Sense, Vec2};
use eframe::egui_wgpu::CallbackResources;
use std::sync::Arc;

pub const BAR_COLS: usize = 103;
pub const BAR_ROWS: usize = 22;
const MIN_HIT_WIDTH: f32 = 4.0;
const HOVER_WIDTH: f32 = 36.0;
const GLOW_RADIUS: f32 = 42.0;
const END_RADIUS: f32 = 14.0;
const LIGHT_UP_TIME: f32 = 0.42;
const SCAN_FADE: f32 = 0.48;

pub fn init_glass_resources(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    resources: &mut CallbackResources,
) {
    glass::init_resources(device, target_format, resources);
}

#[derive(Clone, Debug)]
struct SparkParticle {
    pos: Pos2,
    vel: Vec2,
    life: f32,
    max_life: f32,
    size: f32,
    phase: f32,
    emission: [f32; 3],
}

type DotGrid = [[u8; 4]; BAR_COLS * BAR_ROWS];

#[derive(Clone, Copy, PartialEq)]
struct PanelKey {
    span: (f32, f32),
    focus: f32,
    highlight: f32,
    magnification: f32,
    animated: bool,
}

struct CachedBarOutput {
    frame: Rect,
    pixels_per_point: f32,
    panels: [PanelKey; 9],
    hover: Option<(Category, Pos2)>,
    bands: [[f32; 4]; 9],
    backings: [[f32; 4]; 9],
    dots: Arc<DotGrid>,
}

pub struct StorageBarState {
    glass: glass::GlassRim,
    pub display_bytes: [f64; 9],
    highlights: [f32; 9],
    magnification: [f32; 9],
    light_up: [f32; 9],
    waves: [Option<dust::Dissolve>; 9],
    particles: Vec<SparkParticle>,
    cached_state: Option<CachedBarOutput>,
    rng_state: u64,
    scan_phase: f32,
    scan_tail: f32,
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
            cached_state: None,
            rng_state: 0x9E37_79B9_7F4A_7C15,
            scan_phase: 0.0,
            scan_tail: 0.0,
        }
    }
}

impl StorageBarState {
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

        if is_scanning {
            self.scan_tail = SCAN_FADE;
        } else {
            self.scan_tail = (self.scan_tail - dt).max(0.0);
        }
        if self.scan_tail > 0.0 {
            // A changing used/free boundary must never move the scan head.
            self.scan_phase = (self.scan_phase + dt / 2.15).fract();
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
        let hovered_cat = pointer.filter(|_| hit.hovered()).and_then(category_at);
        let interactive = !is_scanning && clearing_cat.is_none();
        if hovered_cat.is_some() && interactive {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let clicked_cat = if interactive && hit.clicked() {
            hit.interact_pointer_pos().and_then(category_at)
        } else {
            None
        };

        // The GPU can sweep across the cached grid even before the first scan result.
        let tail = self.scan_tail / SCAN_FADE;
        let scan = [
            self.scan_phase * (BAR_COLS as f32 + 21.0) - 3.0,
            tail * tail * (3.0 - 2.0 * tail),
            6.75 * (1.0 - tail) * tail * tail,
            0.0,
        ];
        let mut clean = [[0.0; 4]; 9];
        let mut brush_count = 0;
        for cat in matrix::ORDER {
            let i = cat.index();
            let (start, end) = spans[i];
            if end <= start {
                continue;
            }
            let phase = match self.waves[i] {
                Some(wave) => wave.sweep_phase(),
                None if clearing_cat == Some(cat) => (time / 1.12).fract() as f32,
                None => continue,
            };
            clean[brush_count] = [start, end, phase, 1.0];
            brush_count += 1;
        }
        let active_hover_pos = if interactive {
            hovered_cat.and(pointer)
        } else {
            None
        };
        // Track LED changes per panel. The scan head, cleaning brushes,
        // cursor reflection and dust still update on every paint.
        let panels = Category::ALL.map(|cat| {
            let i = cat.index();
            let highlight = self.highlights[i];
            PanelKey {
                span: spans[i],
                focus: self.focus(cat),
                highlight,
                magnification: self.magnification[i],
                animated: self.waves[i].is_some()
                    || self.light_up[i] > 0.0
                    || (highlight > 0.0 && highlight < 1.0),
            }
        });
        let hover = hovered_cat.zip(active_hover_pos);
        let empty_backing = Color32::from_rgb(0x12, 0x13, 0x16);
        let empty_dot = Color32::from_rgb(0x25, 0x27, 0x2B);
        let paint = |bar: &Self, grid: &CachedBarOutput| {
            bar.glass.paint(
                ui,
                glass::BarPaintInput {
                    frame,
                    pointer,
                    bands: grid.bands,
                    backings: grid.backings,
                    scan,
                    clean,
                    empty_backing,
                    empty_dot,
                    radius,
                    step_px: [step_x, step_y],
                    frame_px: [width, height],
                    dots: Arc::clone(&grid.dots),
                    dust: bar.dust_emitters(frame),
                },
            );
        };
        let previous = self.cached_state.as_ref().filter(|cached| {
            cached.frame == frame && cached.pixels_per_point == ppp
        });
        let changed: [bool; 9] = std::array::from_fn(|i| {
            // The transition back to a static panel also needs one final paint.
            panels[i].animated || previous.is_none_or(|old| old.panels[i] != panels[i])
        });
        if let Some(cached) = previous.filter(|c| c.hover == hover && !changed.contains(&true)) {
            paint(self, cached);
            return (hovered_cat, clicked_cat);
        }

        // The panel clips dots horizontally. Their vertical bounds are shared
        // by every panel, including the narrow ones that split a column.
        let dot_center = |origin: f32, step: f32, index: usize, min: f32, max: f32| {
            let start = (origin + (index as f32 + 0.5) * step - side * 0.5).round() / ppp;
            let end = (start + side / ppp).min(max);
            let start = start.max(min);
            (end > start).then_some((start + end) / 2.0)
        };
        // Repaint both owners of a split column in display order. A moving
        // boundary can uncover an empty LED, so clear its old footprint too.
        let mut dirty = [previous.is_none(); BAR_COLS];
        let mut reuse_pixels = false;
        if let Some(cached) = previous {
            for (i, &redraw) in changed.iter().enumerate() {
                if redraw {
                    let old = cached.panels[i].span;
                    for span in [old, spans[i]] {
                        dirty[matrix::dot_columns(span)].fill(true);
                    }
                } else if spans[i].1 > spans[i].0 {
                    reuse_pixels = true;
                }
            }
            if cached.hover != hover {
                for (cat, pos) in [cached.hover, hover].into_iter().flatten() {
                    let i = cat.index();
                    if changed[i] {
                        continue;
                    }
                    let (start, end) = spans[i];
                    for col in matrix::dot_columns((start, end)) {
                        let x = dot_center(left, step_x, col, column_x(start), column_x(end));
                        if x.is_some_and(|x| (x - pos.x).abs() <= GLOW_RADIUS) {
                            dirty[col] = true;
                        }
                    }
                }
            }
            if !dirty.contains(&true) {
                paint(self, cached);
                return (hovered_cat, clicked_cat);
            }
        }
        let rows: [Option<f32>; BAR_ROWS] =
            std::array::from_fn(|row| dot_center(top, step_y, row, frame.top(), frame.bottom()));
        let empty = empty_dot.to_array();
        let mut pixels = if let Some(cached) = previous.filter(|_| reuse_pixels) {
            let mut pixels = *cached.dots;
            for (old, new) in cached.panels.iter().zip(&panels) {
                if old.span != new.span && old.span.1 > old.span.0 {
                    let columns = matrix::dot_columns(old.span);
                    for row in pixels.chunks_exact_mut(BAR_COLS) {
                        row[columns.clone()].fill(empty);
                    }
                }
            }
            pixels
        } else {
            [empty; BAR_COLS * BAR_ROWS]
        };
        let (mut bands, mut backings) = match previous {
            Some(grid) => (grid.bands, grid.backings),
            None => ([[0.0; 4]; 9], [color_to_linear_unpremul(empty_backing); 9]),
        };
        let mut pulse = matrix::Pulse::new(time as f32);
        for ((band, backing_slot), cat) in bands.iter_mut().zip(backings.iter_mut()).zip(matrix::ORDER) {
            let i = cat.index();
            let (start, end) = spans[i];
            if end <= start {
                if band[3] > 0.0 {
                    *band = [0.0; 4];
                    *backing_slot = color_to_linear_unpremul(empty_backing);
                }
                continue;
            }
            if !dirty[matrix::dot_columns((start, end))].contains(&true) {
                continue;
            }
            let block = frame.with_min_x(column_x(start)).with_max_x(column_x(end));
            let style = matrix::Phosphor::for_category(cat);
            let focus = panels[i].focus;
            let highlight = panels[i].highlight;
            let age = 1.0 - self.light_up[i] / LIGHT_UP_TIME;
            let flash = 6.75 * age * (1.0 - age).powi(2);
            let strength = focus * (1.0 + 0.38 * flash) + 0.22 * highlight;
            let emitter = style.emitter;
            let backing = empty_backing
                .blend(style.backing.gamma_multiply(focus))
                .blend(emitter.gamma_multiply(0.14 * highlight));
            if changed[i] {
                *backing_slot = color_to_linear_unpremul(backing);
                let edge = self.waves[i].map_or(1.0, dust::Dissolve::edge_strength);
                let emission = strength * edge / 255.0;
                let linear = |channel: u8| (channel as f32 * emission).max(0.0).powf(2.2);
                *band = [
                    linear(emitter.r()),
                    linear(emitter.g()),
                    linear(emitter.b()),
                    column_px(end),
                ];
            }

            let hover = active_hover_pos.filter(|_| hovered_cat == Some(cat));
            let hover_motion = 4.0 * highlight * (1.0 - highlight);
            let pulse_amp = (self.light_up[i] / LIGHT_UP_TIME).max(hover_motion);
            if let Some(wave) = self.waves[i] {
                self.emit_released_dots(cat, wave, block);
            }
            let single_col = (end - start) < 1.0;
            for (local, col) in matrix::dot_columns((start, end)).enumerate() {
                let mid = col as f32 + 0.5;
                if !dirty[col] || (mid >= used_cols && !(col == 0 && used_cols > 0.0)) {
                    continue;
                }
                if !single_col && (mid < start || mid >= end) {
                    continue;
                }
                let Some(x) = dot_center(left, step_x, col, block.left(), block.right()) else {
                    continue;
                };
                let fraction = (mid - start) / (end - start);
                let column = style.column(fraction, end - start);
                let hover = hover.filter(|pos| (pos.x - x).abs() <= GLOW_RADIUS);
                for (row, &center) in rows.iter().enumerate() {
                    let Some(y) = center else { continue };
                    let mut intensity = column.intensity(row, col, i, &mut pulse, pulse_amp)
                        + 0.16 * highlight
                        + 0.08 * flash;
                    let sparkle = lattice_hash(col as i32, row as i32, i as u32 + 47);
                    let mut white = ((sparkle - 0.91) / 0.09).max(0.0) * 0.78;
                    intensity = intensity.max((sparkle - 0.988) * 70.0);
                    if let Some(pos) = hover {
                        let glow = (1.0 - pos.distance(pos2(x, y)) / GLOW_RADIUS).max(0.0).powi(2)
                            * self.magnification[i];
                        white += glow * 0.42;
                        intensity += glow * 0.38;
                    }

                    let light =
                        blend_white(emitter, white).gamma_multiply((intensity * strength).min(1.0));
                    let lit = backing.blend(light);
                    let color = self.dissolve_dot(cat, row, local, lit, empty_dot);
                    pixels[row * BAR_COLS + col] = [color.r(), color.g(), color.b(), 255];
                }
            }
        }

        let grid = CachedBarOutput {
            frame,
            pixels_per_point: ppp,
            panels,
            hover,
            bands,
            backings,
            dots: Arc::new(pixels),
        };
        paint(self, &grid);
        self.cached_state = Some(grid);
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
    lattice_byte(x, y, seed) as f32 / 255.0
}

pub(crate) fn lattice_byte(x: i32, y: i32, seed: u32) -> u8 {
    let h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263))
        .wrapping_add(seed.wrapping_mul(1442695041));
    let mixed = (h ^ (h >> 13)).wrapping_mul(1274126177);
    mixed as u8
}

pub(crate) fn blend_white(c: Color32, amt: f32) -> Color32 {
    if amt <= 0.0 {
        return c;
    }
    let a = amt.min(1.0);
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
    fn incremental_grid_matches_full_paint_across_split_columns_and_fades() {
        let ctx = egui::Context::default();
        let draw = |bar: &mut StorageBarState, time: f64| {
            let used = bar.display_bytes.iter().sum();
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = Rect::from_min_size(pos2(12.0, 20.0), vec2(672.0, 144.0));
                    bar.paint(ui, rect, 1000, used, false, None, time);
                });
            });
        };
        let mut bar = StorageBarState::default();
        bar.display_bytes[Category::Apps.index()] = 357.0;
        bar.display_bytes[Category::Developer.index()] = 2.0;
        bar.display_bytes[Category::Media.index()] = 148.0;
        let i = Category::Caches.index();
        bar.display_bytes[i] = 224.0;
        draw(&mut bar, 0.0);

        // Keep one neighbour stationary while another shares a fractional
        // column, flashes, fades back to static, and finally disappears.
        for (step, (bytes, light, highlight)) in [
            (224.0, 0.35, 0.0),
            (224.0, 0.18, 0.0),
            (224.0, 0.0, 0.0),
            (5.0, 0.0, 0.4),
            (5.0, 0.0, 0.0),
            (0.0, 0.0, 0.0),
        ].into_iter().enumerate() {
            let time = (step + 1) as f64 * 0.1;
            bar.display_bytes[i] = bytes;
            bar.light_up[i] = light;
            bar.highlights[i] = highlight;
            draw(&mut bar, time);
            let incremental = bar.cached_state.take().unwrap();
            draw(&mut bar, time);
            let fresh = bar.cached_state.as_ref().unwrap();
            assert!(incremental.dots == fresh.dots, "grid at step {step}");
            assert_eq!(incremental.bands, fresh.bands);
            assert_eq!(incremental.backings, fresh.backings);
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
