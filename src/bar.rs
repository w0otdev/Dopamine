use crate::model::Category;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};

pub const BAR_COLS: usize = 82;
pub const BAR_ROWS: usize = 11;
const MIN_SEG_COLS: usize = 2;
const MIN_VISIBLE_BYTES: f64 = 1024.0;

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

pub struct StorageBarState {
    pub display_bytes: [f64; 9],
    pub seg_focus: [f32; 9],
    prev_seg_right: [f32; 9],
    particles: Vec<SparkParticle>,
    rng_state: u64,
    scan_tail: f32,
    was_scanning: bool,
    clear_tail: f32,
    clear_tail_cat: Option<Category>,
}

impl Default for StorageBarState {
    fn default() -> Self {
        Self {
            display_bytes: [0.0; 9],
            seg_focus: [1.0; 9],
            prev_seg_right: [0.0; 9],
            particles: Vec::with_capacity(320),
            rng_state: 0x9E37_79B9_7F4A_7C15,
            scan_tail: 0.0,
            was_scanning: false,
            clear_tail: 0.0,
            clear_tail_cat: None,
        }
    }
}

impl StorageBarState {
    pub fn has_active_effects(&self) -> bool {
        !self.particles.is_empty() || self.scan_tail > 0.0 || self.clear_tail > 0.0
    }

    pub fn trigger_clear_tail(&mut self, cat: Category) {
        self.clear_tail = 0.85;
        self.clear_tail_cat = Some(cat);
    }

    pub fn step_animations(
        &mut self,
        target_bytes: &[u64; 9],
        focused: Option<Category>,
        is_scanning: bool,
        dt: f32,
    ) -> bool {
        let dt = dt.clamp(0.001, 0.05);
        let rate = 1.0 - (-11.0 * dt).exp();
        let mut animating = false;

        if self.was_scanning && !is_scanning {
            self.scan_tail = 0.35;
        }
        self.was_scanning = is_scanning;

        if self.scan_tail > 0.0 {
            self.scan_tail = (self.scan_tail - dt).max(0.0);
            animating = true;
        }
        if self.clear_tail > 0.0 {
            self.clear_tail = (self.clear_tail - dt).max(0.0);
            if self.clear_tail == 0.0 {
                self.clear_tail_cat = None;
            }
            animating = true;
        }

        for i in 0..9 {
            let target = target_bytes[i] as f64;
            let diff = target - self.display_bytes[i];
            if diff.abs() > 500_000.0 {
                self.display_bytes[i] += diff * rate as f64;
                animating = true;
            } else {
                self.display_bytes[i] = target;
            }

            let target_focus = match focused {
                Some(h) if h.index() != i => 0.25,
                _ => 1.0,
            };
            let f_diff = target_focus - self.seg_focus[i];
            if f_diff.abs() > 0.004 {
                self.seg_focus[i] += f_diff * (1.0 - (-15.0 * dt).exp());
                animating = true;
            } else {
                self.seg_focus[i] = target_focus;
            }
        }

        // Update vaporization particles with upward thermal lift and sinusoidal curl
        let mut i = 0;
        while i < self.particles.len() {
            let p = &mut self.particles[i];
            p.life += dt;
            if p.life >= p.max_life {
                self.particles.swap_remove(i);
                continue;
            }
            let curl_x = (p.life * 11.0 + p.phase).sin() * 14.0;
            p.pos.x += (p.vel.x + curl_x) * dt;
            p.pos.y += p.vel.y * dt;
            p.vel.y -= 34.0 * dt;
            p.vel.x *= 1.0 - 1.4 * dt;
            animating = true;
            i += 1;
        }

        animating
    }

    fn next_rand(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        ((x >> 40) as f32) / ((1u32 << 24) as f32)
    }

    pub fn spawn_edge_sparks(
        &mut self,
        x: f32,
        y_top: f32,
        y_bot: f32,
        color: Color32,
        count: usize,
    ) {
        if self.particles.len() > 480 {
            return;
        }
        let h = (y_bot - y_top).max(1.0);
        for _ in 0..count {
            let ry = y_top + self.next_rand() * h;
            let rx = x + (self.next_rand() - 0.5) * 5.0;
            let vx = 8.0 + self.next_rand() * 38.0;
            let vy = -22.0 - self.next_rand() * 44.0;
            let max_life = 0.45 + self.next_rand() * 0.45;
            let size = 1.7 + self.next_rand() * 1.5;
            let phase = self.next_rand() * std::f32::consts::TAU;
            self.particles.push(SparkParticle {
                pos: pos2(rx, ry),
                vel: vec2(vx, vy),
                life: 0.0,
                max_life,
                size,
                phase,
                color,
            });
        }
    }

    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        total_bytes: u64,
        is_scanning: bool,
        clearing_cat: Option<Category>,
        pinned: Option<Category>,
        time: f64,
    ) -> (Option<Category>, Option<Category>) {
        let painter = ui.painter();

        // Recessed OLED well
        let well_r = CornerRadius::same(8);
        painter.rect_filled(rect, well_r, Color32::from_rgb(0x17, 0x19, 0x1B));
        painter.rect_stroke(
            rect,
            well_r,
            Stroke::new(1.0_f32, Color32::from_rgb(0x2B, 0x2E, 0x33)),
            egui::StrokeKind::Inside,
        );

        let ppp = ui.ctx().pixels_per_point();
        let pad_x_px = (5.0_f32 * ppp).round().max(4.0);
        let pad_y_px = (4.0_f32 * ppp).round().max(3.0);
        let avail_w_px = (rect.width() * ppp - pad_x_px * 2.0).floor();
        let avail_h_px = (rect.height() * ppp - pad_y_px * 2.0).floor();
        let step_x_px = (avail_w_px / BAR_COLS as f32).floor().max(4.0);
        let step_y_px = (avail_h_px / BAR_ROWS as f32).floor().max(4.0);
        let grid_w_px = step_x_px * BAR_COLS as f32;
        let grid_h_px = step_y_px * BAR_ROWS as f32;
        let grid_left_px = (rect.center().x * ppp - grid_w_px * 0.5).round();
        let grid_top_px = (rect.center().y * ppp - grid_h_px * 0.5).round();

        let border_px = (1.0_f32 * ppp).round().max(1.0);
        let inset_px = border_px;
        let inner_gap_px = 1.0_f32;
        let clearance_px = inset_px + border_px + inner_gap_px;
        let dot_w_px = aligned_dot_px(step_x_px, clearance_px);
        let dot_h_px = aligned_dot_px(step_y_px, clearance_px);
        let dot_size = vec2(dot_w_px / ppp, dot_h_px / ppp);

        let cell_w = step_x_px / ppp;
        let grid_left = grid_left_px / ppp;
        let grid_top = grid_top_px / ppp;
        let grid_bottom = (grid_top_px + grid_h_px) / ppp;
        let grid_rect = Rect::from_min_max(
            pos2(grid_left, grid_top),
            pos2((grid_left_px + grid_w_px) / ppp, grid_bottom),
        );

        // Base dim unlit dot matrix
        let empty_dot = Color32::from_rgb(0x28, 0x2B, 0x2F);
        for row in 0..BAR_ROWS {
            let cy = (grid_top_px + (row as f32 + 0.5) * step_y_px) / ppp;
            for col in 0..BAR_COLS {
                let cx = (grid_left_px + (col as f32 + 0.5) * step_x_px) / ppp;
                let dot_r = Rect::from_center_size(pos2(cx, cy), dot_size);
                painter.rect_filled(dot_r, CornerRadius::same(1), empty_dot);
            }
        }

        let spans = compute_segment_spans(&self.display_bytes, total_bytes, BAR_COLS);
        let active_indices: Vec<usize> = (0..9)
            .filter(|&i| spans[i].1 - spans[i].0 >= 0.5)
            .collect();
        let first_active = active_indices.first().copied();
        let last_active = active_indices.last().copied();
        let total_filled_cols = spans.iter().map(|s| s.1).fold(0.0_f32, f32::max);

        // Pointer hit-testing + click interaction
        let hit_resp = ui.interact(grid_rect, ui.id().with("storage_bar_hit"), Sense::click());
        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let mut hovered_cat = None;
        if let Some(pointer) = pointer_pos {
            if grid_rect.contains(pointer) {
                let pointer_col = (pointer.x - grid_left) / cell_w;
                for &i in &active_indices {
                    let (c0, c1) = spans[i];
                    let in_seg = if Some(i) == last_active {
                        pointer_col >= c0 && pointer_col <= c1
                    } else {
                        pointer_col >= c0 && pointer_col < c1
                    };
                    if in_seg {
                        hovered_cat = Some(Category::ALL[i]);
                        break;
                    }
                }
            }
        }
        if hovered_cat.is_some() && !is_scanning && clearing_cat.is_none() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let clicked_cat = if hit_resp.clicked() { hovered_cat } else { None };

        let active_clear_cat = clearing_cat.or(self.clear_tail_cat);
        let scan_tail_amt = (self.scan_tail / 0.35).clamp(0.0, 1.0);
        let curtain_active = is_scanning || scan_tail_amt > 0.0;
        let leading_x = (grid_left_px + total_filled_cols * step_x_px).round() / ppp;

        // Render each active LED segment
        for &i in &active_indices {
            let cat = Category::ALL[i];
            let is_first = Some(i) == first_active;
            let is_last = Some(i) == last_active;
            let (c0, c1) = spans[i];
            let col_start = (c0.round() as usize).min(BAR_COLS);
            let col_end = (c1.round() as usize).min(BAR_COLS);
            let raw_x0_px = grid_left_px + col_start as f32 * step_x_px;
            let raw_x1_px = grid_left_px + col_end as f32 * step_x_px;
            let x0 = (if is_first { raw_x0_px + inset_px } else { raw_x0_px }) / ppp;
            let x1 = (if is_last { raw_x1_px - inset_px } else { raw_x1_px }) / ppp;
            let seg_top = (grid_top_px + inset_px) / ppp;
            let seg_bottom = (grid_top_px + grid_h_px - inset_px) / ppp;
            let seg_rect = Rect::from_min_max(pos2(x0, seg_top), pos2(x1, seg_bottom));
            let focus = self.seg_focus[i];
            let base_col = cat.color();
            let is_pinned = pinned == Some(cat);

            // Erode edge sparks during real deletion or visual clear tail
            if active_clear_cat == Some(cat) && self.prev_seg_right[i] > x1 + 0.3 {
                let burst = (((self.prev_seg_right[i] - x1) * 5.0) as usize).clamp(5, 22);
                self.spawn_edge_sparks(x1, seg_top + 2.0, seg_bottom - 2.0, base_col, burst);
            }
            self.prev_seg_right[i] = x1;

            let rounding = CornerRadius {
                nw: if is_first { 4 } else { 0 },
                sw: if is_first { 4 } else { 0 },
                ne: if is_last { 4 } else { 0 },
                se: if is_last { 4 } else { 0 },
            };

            let fill_alpha = if is_pinned { 0.13 } else { 0.09 };
            painter.rect_filled(seg_rect, rounding, base_col.gamma_multiply(fill_alpha * focus));

            let is_clearing_this = active_clear_cat == Some(cat);
            let is_hovered_this = hovered_cat == Some(cat) && !is_scanning && clearing_cat.is_none();

            for row in 0..BAR_ROWS {
                let cy = (grid_top_px + (row as f32 + 0.5) * step_y_px) / ppp;
                let rim = row == 0 || row == BAR_ROWS - 1;
                for col in col_start..col_end {
                    let cx = (grid_left_px + (col as f32 + 0.5) * step_x_px) / ppp;
                    let density = oled_pattern(row, col, i, time);
                    let mut intensity = if rim {
                        0.74 + density * 0.26
                    } else if density > 0.50 {
                        0.44 + (density - 0.50) * 1.12
                    } else {
                        0.14 + density * 0.28
                    };

                    let mut white_mix = 0.0_f32;

                    // Cursor-reactive radial magnetic light on hovered segment
                    if is_hovered_this {
                        if let Some(ptr) = pointer_pos {
                            let dist = ptr.distance(pos2(cx, cy));
                            if dist < 42.0 {
                                let glow = (1.0 - dist / 42.0).powi(2);
                                white_mix = white_mix.max(glow * 0.42);
                                intensity = (intensity + glow * 0.38).min(1.0);
                            }
                        }
                    }

                    // Sweeping 12-column scan curtain along advancing edge
                    if curtain_active && total_filled_cols > 1.0 {
                        let d_cols = ((leading_x - cx) / cell_w).max(0.0);
                        if d_cols < 12.0 {
                            let envelope = 1.0 - d_cols / 12.0;
                            let ripple = ((time as f32 * 9.5 - row as f32 * 0.45).sin() * 0.5 + 0.5)
                                .clamp(0.25, 1.0);
                            let curtain = envelope * ripple * if is_scanning { 1.0 } else { scan_tail_amt };
                            white_mix = white_mix.max(curtain * 0.82);
                            intensity = (intensity + curtain * 0.48).min(1.0);
                        }
                    } else if is_clearing_this {
                        let dist_to_right = (x1 - cx).max(0.0);
                        let edge_glow = (1.0 - (dist_to_right / 16.0).min(1.0)).powf(1.3);
                        white_mix = white_mix.max(edge_glow * 0.72);
                        intensity = (intensity + edge_glow * 0.36).min(1.0);
                    }

                    let dot_col = blend_white(base_col, white_mix).gamma_multiply(intensity * focus);
                    let dot_r = Rect::from_center_size(pos2(cx, cy), dot_size);

                    // Soft OLED bloom halo behind bright dots (kept inside cell clearance)
                    if intensity * focus > 0.58 {
                        let halo_alpha = (intensity * focus - 0.50) * 0.44;
                        painter.rect_filled(
                            dot_r.expand(1.0_f32 / ppp),
                            CornerRadius::same(2),
                            dot_col.gamma_multiply(halo_alpha),
                        );
                    }
                    painter.rect_filled(dot_r, CornerRadius::same(1), dot_col);
                }
            }

            // Crisp perimeter + subtle pulse when pinned
            let border_alpha = if is_pinned {
                0.88 + 0.12 * (time as f32 * 4.5).sin().abs()
            } else {
                0.88
            };
            let border_w = if is_pinned {
                (border_px + 0.5_f32).min(2.0_f32) / ppp
            } else {
                border_px / ppp
            };
            let stroke_rect = Rect::from_min_max(
                pos2(if is_first { x0 } else { x0 - 8.0 }, seg_top),
                pos2(if is_last { x1 } else { x1 + 8.0 }, seg_bottom),
            );
            let seg_clip = painter.clip_rect().intersect(Rect::from_min_max(
                pos2(if is_first { x0 - 1.0 } else { x0 }, seg_top - 1.0),
                pos2(if is_last { x1 + 1.0 } else { x1 }, seg_bottom + 1.0),
            ));
            painter.with_clip_rect(seg_clip).rect_stroke(
                stroke_rect,
                rounding,
                Stroke::new(border_w, base_col.gamma_multiply(border_alpha * focus)),
                egui::StrokeKind::Inside,
            );
        }

        // Glowing leading scan line
        if curtain_active && total_filled_cols > 0.6 && total_filled_cols < BAR_COLS as f32 - 0.5 {
            let line_alpha = if is_scanning { 0.65 } else { 0.65 * scan_tail_amt };
            painter.line_segment(
                [pos2(leading_x, grid_top + 1.0), pos2(leading_x, grid_bottom - 1.0)],
                Stroke::new(1.5_f32, Color32::WHITE.gamma_multiply(line_alpha)),
            );
        }

        // Ambient sparks while clearing or during visual clear tail
        if let Some(cat) = active_clear_cat {
            let idx = cat.index();
            let x1 = (grid_left_px + spans[idx].1 * step_x_px) / ppp;
            if spans[idx].1 > 0.2 || self.clear_tail > 0.15 {
                self.spawn_edge_sparks(
                    x1.max(grid_left + 4.0),
                    grid_top + 2.0,
                    grid_bottom - 2.0,
                    cat.color(),
                    3,
                );
            }
        }

        // Render bloomed vaporization particles (can rise above bar top edge)
        if !self.particles.is_empty() {
            let spark_painter = ui.painter().with_clip_rect(rect.expand2(vec2(20.0, 42.0)));
            for p in &self.particles {
                let t = (p.life / p.max_life).clamp(0.0, 1.0);
                let white_hot = (1.0 - t * 2.1).clamp(0.0, 1.0);
                let alpha = (1.0 - t).powf(1.25);
                let col = blend_white(p.color, white_hot).gamma_multiply(alpha);
                let r = Rect::from_center_size(p.pos, Vec2::splat(p.size));
                spark_painter.rect_filled(r.expand(1.8), CornerRadius::same(2), col.gamma_multiply(0.24));
                spark_painter.rect_filled(r, CornerRadius::same(1), col);
            }
        }

        (hovered_cat, clicked_cat)
    }
}

pub fn compute_segment_spans(
    display_bytes: &[f64; 9],
    total_bytes: u64,
    total_cols: usize,
) -> [(f32, f32); 9] {
    let mut out = [(0.0_f32, 0.0_f32); 9];
    if total_bytes == 0 || total_cols == 0 {
        return out;
    }

    let sum: f64 = display_bytes.iter().sum();
    if sum <= 0.0 {
        return out;
    }

    let active: Vec<usize> = (0..9)
        .filter(|&i| display_bytes[i] > MIN_VISIBLE_BYTES)
        .collect();
    if active.is_empty() {
        return out;
    }

    let raw_total = ((sum / total_bytes as f64) * total_cols as f64).round() as usize;
    let base_per_cat = if active.len() * MIN_SEG_COLS <= total_cols {
        MIN_SEG_COLS
    } else {
        1
    };
    let min_total = (active.len() * base_per_cat).min(total_cols);
    let target_total = raw_total.clamp(min_total, total_cols);

    let mut cols = [0usize; 9];
    let mut assigned = 0usize;
    for &i in &active {
        let give = base_per_cat.min(target_total.saturating_sub(assigned));
        cols[i] = give;
        assigned += give;
    }

    let remaining = target_total.saturating_sub(assigned);
    if remaining > 0 {
        let total_f = target_total as f64;
        let mut weights = [0.0_f64; 9];
        let mut def_sum = 0.0_f64;
        for &i in &active {
            let ideal = (display_bytes[i] / sum) * total_f;
            let def = (ideal - cols[i] as f64).max(0.0);
            weights[i] = def;
            def_sum += def;
        }
        if def_sum <= 0.0 {
            for &i in &active {
                weights[i] = display_bytes[i];
                def_sum += display_bytes[i];
            }
        }
        if def_sum > 0.0 {
            let mut rem_list: Vec<(f64, usize)> = Vec::with_capacity(active.len());
            let mut given = 0usize;
            for &i in &active {
                let exact = (weights[i] / def_sum) * remaining as f64;
                let extra = exact.floor() as usize;
                cols[i] += extra;
                given += extra;
                rem_list.push((exact - extra as f64, i));
            }
            let leftover = remaining.saturating_sub(given);
            rem_list.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| {
                        display_bytes[b.1]
                            .partial_cmp(&display_bytes[a.1])
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.1.cmp(&b.1))
            });
            for (_, idx) in rem_list.into_iter().take(leftover) {
                cols[idx] += 1;
            }
        }
    }

    let mut cursor = 0usize;
    for i in 0..9 {
        if cols[i] > 0 {
            let end = (cursor + cols[i]).min(total_cols);
            out[i] = (cursor as f32, end as f32);
            cursor = end;
        }
    }
    out
}

fn lattice_hash(x: i32, y: i32, seed: u32) -> f32 {
    let h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263))
        .wrapping_add(seed.wrapping_mul(1442695041));
    let mixed = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (mixed & 0xFF) as f32 / 255.0
}

fn oled_pattern(row: usize, col: usize, seed: usize, time: f64) -> f32 {
    const BAYER4: [[u8; 4]; 4] = [
        [0, 8, 2, 10],
        [12, 4, 14, 6],
        [3, 11, 1, 9],
        [15, 7, 13, 5],
    ];
    let sx = col as f32 / 3.2;
    let sy = row as f32 / 3.2;
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let tx = sx - x0 as f32;
    let ty = sy - y0 as f32;
    let ux = tx * tx * (3.0 - 2.0 * tx);
    let uy = ty * ty * (3.0 - 2.0 * ty);

    let s = seed as u32;
    let v00 = lattice_hash(x0, y0, s);
    let v10 = lattice_hash(x0 + 1, y0, s);
    let v01 = lattice_hash(x0, y0 + 1, s);
    let v11 = lattice_hash(x0 + 1, y0 + 1, s);
    let smooth = (v00 + (v10 - v00) * ux) + ((v01 + (v11 - v01) * ux) - (v00 + (v10 - v00) * ux)) * uy;

    let bayer = BAYER4[row % 4][col % 4] as f32 / 15.0;
    let breathe = ((time as f32 * 1.4 + col as f32 * 0.18 + row as f32 * 0.25 + seed as f32).sin()) * 0.05;
    (smooth * 0.68 + bayer * 0.32 + breathe).clamp(0.0, 1.0)
}

/// Compute an even/odd parity-matched physical dot size centered cleanly inside each cell.
fn aligned_dot_px(step_px: f32, clearance_px: f32) -> f32 {
    let step_i = step_px as i32;
    let max_dot = (step_i - 2 * clearance_px as i32).max(2);
    let mut dot = ((step_px * 0.42).round() as i32).clamp(2, max_dot);
    if dot % 2 != step_i % 2 {
        if dot + 1 <= max_dot {
            dot += 1;
        } else if dot - 1 >= 2 {
            dot -= 1;
        }
    }
    dot as f32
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
        let bytes = [
            50e9, 36e9, 58e9, 44e9, 41e9, 12e9, 34e9, 46e9, 31e9,
        ];
        let total = 512_000_000_000_u64;
        let spans = compute_segment_spans(&bytes, total, BAR_COLS);
        let mut prev_end = 0.0;
        for (s, e) in spans {
            assert_eq!(s.fract(), 0.0, "segment start must snap to grid column");
            assert_eq!(e.fract(), 0.0, "segment end must snap to grid column");
            assert!((s - prev_end).abs() < 1e-4);
            assert!(e - s >= MIN_SEG_COLS as f32);
            assert!(e <= BAR_COLS as f32);
            prev_end = e;
        }
        let expected = (352.0 / 512.0) * BAR_COLS as f32;
        assert!((prev_end - expected).abs() <= 2.0);
    }

    #[test]
    fn small_nonzero_categories_are_grid_aligned_and_clickable() {
        let g = 1024.0 * 1024.0 * 1024.0;
        let m = 1024.0 * 1024.0;
        let mut bytes = [0.0; 9];
        bytes[Category::Apps.index()] = 28.0 * g;
        bytes[Category::Developer.index()] = 25.0 * g;
        bytes[Category::SocialBrowser.index()] = 3.5 * g;
        bytes[Category::Media.index()] = 800.0 * m;
        bytes[Category::Documents.index()] = 3.0 * g;
        bytes[Category::Installers.index()] = 2.3 * g;
        bytes[Category::SystemData.index()] = 42.5 * g;
        bytes[Category::Caches.index()] = 200.0 * m;
        bytes[Category::Trash.index()] = 0.0; // empty stays hidden

        let total = 337_u64 * 1024 * 1024 * 1024;
        let spans = compute_segment_spans(&bytes, total, BAR_COLS);

        for cat in Category::ALL {
            let (s, e) = spans[cat.index()];
            assert_eq!(s.fract(), 0.0);
            assert_eq!(e.fract(), 0.0);
            if cat == Category::Trash {
                assert_eq!(e - s, 0.0);
            } else {
                assert!(
                    e - s >= MIN_SEG_COLS as f32,
                    "{:?} width {} must be >= {}",
                    cat,
                    e - s,
                    MIN_SEG_COLS
                );
            }
        }
        let media_w = spans[Category::Media.index()].1 - spans[Category::Media.index()].0;
        let cache_w = spans[Category::Caches.index()].1 - spans[Category::Caches.index()].0;
        assert_eq!(media_w, MIN_SEG_COLS as f32);
        assert_eq!(cache_w, MIN_SEG_COLS as f32);
    }

    #[test]
    fn particles_expire_after_max_life() {
        let mut bar = StorageBarState::default();
        bar.spawn_edge_sparks(200.0, 100.0, 180.0, Category::Caches.color(), 12);
        assert_eq!(bar.particles.len(), 12);
        let target = [0u64; 9];
        for _ in 0..30 {
            bar.step_animations(&target, None, false, 0.04);
        }
        assert!(!bar.has_active_effects());
    }
}
