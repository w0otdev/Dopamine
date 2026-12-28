use super::safety::Safety;
use super::view::size_label;
use super::Entry;
use crate::app::{
    bold_font, motion, paint_line, reg_font, SECONDARY_LABEL, SYSTEM_BLUE, SYSTEM_GREEN, SYSTEM_RED,
};
use crate::bar::{blend_white, lattice_byte, Phosphor};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::model::{format_count, Category};
use eframe::egui::epaint::{Mesh, Vertex, WHITE_UV};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;

const HUB_R: f32 = 45.0;
const RING1_IN: f32 = 50.0;
const RING1_OUT: f32 = 82.0;
const RING2_IN: f32 = 85.0;
const RING2_OUT: f32 = 103.0;
const RING3_IN: f32 = 106.0;
const RING3_OUT: f32 = 118.0;
const CHASSIS_R: f32 = 122.0;
const GLOW_RADIUS: f32 = 42.0;
const MAX_RING_PARTICLES: usize = 160;

const EMPTY_BACKING: Color32 = Color32::from_rgb(0x12, 0x13, 0x16);
const EMPTY_DOT: Color32 = Color32::from_rgb(0x25, 0x27, 0x2B);
const CLEAN_GOLD: Color32 = Color32::from_rgb(0xFF, 0xA8, 0x2E);
const CLEAN_HOT: Color32 = Color32::from_rgb(0xFF, 0xE2, 0xA8);
const SCAN_BLUE: Color32 = Color32::from_rgb(0x1A, 0x8C, 0xFF);
const SCAN_CREST: Color32 = Color32::from_rgb(0x96, 0xE6, 0xFF);

#[derive(Clone, Debug)]
pub(super) struct SubNode {
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) is_dir: bool,
    pub(super) safety: Safety,
    pub(super) children: Vec<SubNode>,
}

#[derive(Clone)]
struct RenderedArc {
    path: PathBuf,
    name: String,
    bytes: u64,
    depth: u8,
    vis_idx: Option<usize>,
    entry_idx: Option<usize>,
    slot: usize,
    is_navigable: bool,
    safety: Safety,
    a0: f32,
    a1: f32,
    r_in: f32,
    r_out: f32,
    backing: Color32,
    emitter: Color32,
}

struct DissolvingArc {
    a0: f32,
    a1: f32,
    r_in: f32,
    r_out: f32,
    emitter: Color32,
    elapsed: f32,
    duration: f32,
}

struct RingParticle {
    pos: Pos2,
    vel: Vec2,
    life: f32,
    max_life: f32,
    size: f32,
    phase: f32,
    color: Color32,
}

pub(super) enum ChartAction {
    None,
    OpenDir(PathBuf),
    ToggleFile(usize),
    NavigateUp,
}

pub(super) struct Sunburst {
    animated_bytes: HashMap<PathBuf, f64>,
    display_total: f64,
    reveal: f32,
    scan_phase: f32,
    scan_tail: f32,
    last_time: Option<f64>,
    dissolving: Vec<DissolvingArc>,
    particles: Vec<RingParticle>,
    last_arcs: Vec<RenderedArc>,
    last_center: Pos2,
    rng: u64,
}

impl Default for Sunburst {
    fn default() -> Self {
        Self {
            animated_bytes: HashMap::new(),
            display_total: 0.0,
            reveal: 1.0,
            scan_phase: 0.0,
            scan_tail: 0.0,
            last_time: None,
            dissolving: Vec::new(),
            particles: Vec::new(),
            last_arcs: Vec::new(),
            last_center: pos2(158.0, 226.0),
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

/// Returns `(backing, emitter)` matching the main Storage LED matrix phosphor palette.
pub(super) fn slice_phosphor(
    active_cat: Option<Category>,
    entry_cat: Category,
    slot: usize,
    total: usize,
    depth: u8,
    safety: Safety,
) -> (Color32, Color32) {
    if safety.is_protected() && active_cat != Some(Category::SystemData) {
        let shift = (slot % 4) as f32 * 0.07;
        let back = Color32::from_rgb(38, 22, 26).lerp_to_gamma(Color32::from_rgb(28, 30, 36), shift);
        let emit = Color32::from_rgb(214, 96, 98).lerp_to_gamma(Color32::from_rgb(165, 118, 124), shift);
        return match depth {
            0 => (back, emit),
            1 => (back.gamma_multiply(0.84), emit.gamma_multiply(0.82)),
            _ => (back.gamma_multiply(0.70), emit.gamma_multiply(0.68)),
        };
    }

    let base_cat = active_cat.unwrap_or(entry_cat);
    let base = Phosphor::for_category(base_cat);
    let mut backing = base.backing;
    let mut emitter = base.emitter;

    if active_cat.is_some() {
        // Keep siblings harmonized inside the active category's phosphor family while
        // giving adjacent folders clear visual separation.
        let neighbors: [Category; 4] = match base_cat {
            Category::Apps => [
                Category::Apps,
                Category::SocialBrowser,
                Category::Documents,
                Category::Developer,
            ],
            Category::Developer => [
                Category::Developer,
                Category::SocialBrowser,
                Category::Apps,
                Category::Installers,
            ],
            Category::Media => [
                Category::Media,
                Category::Documents,
                Category::SystemData,
                Category::Caches,
            ],
            Category::Documents => [
                Category::Documents,
                Category::Apps,
                Category::Media,
                Category::SocialBrowser,
            ],
            Category::SocialBrowser => [
                Category::SocialBrowser,
                Category::Apps,
                Category::Developer,
                Category::Documents,
            ],
            Category::Installers => [
                Category::Installers,
                Category::Caches,
                Category::Developer,
                Category::Media,
            ],
            Category::Trash => [
                Category::Trash,
                Category::SocialBrowser,
                Category::Apps,
                Category::Caches,
            ],
            Category::Caches => [
                Category::Caches,
                Category::Installers,
                Category::Media,
                Category::Developer,
            ],
            Category::SystemData => [
                Category::SystemData,
                Category::Media,
                Category::Caches,
                Category::Documents,
            ],
        };
        if slot > 0 {
            let accent = Phosphor::for_category(neighbors[slot % neighbors.len()]);
            let frac = (slot as f32 / total.max(2) as f32).min(1.0);
            let blend = 0.14 + 0.24 * frac;
            backing = backing.lerp_to_gamma(accent.backing, blend);
            emitter = emitter.lerp_to_gamma(accent.emitter, blend);
            if slot % 2 == 1 {
                emitter = blend_white(emitter, 0.10);
            } else {
                emitter = emitter.gamma_multiply(0.88);
            }
        }
    } else if slot > 0 {
        let step = ((slot % 3) as f32) * 0.08;
        if slot % 2 == 1 {
            emitter = blend_white(emitter, step);
        } else {
            emitter = emitter.gamma_multiply(1.0 - step);
        }
    }

    if safety == Safety::Cleanable && base_cat != Category::Developer {
        let dev = Phosphor::for_category(Category::Developer);
        backing = backing.lerp_to_gamma(dev.backing, 0.18);
        emitter = emitter.lerp_to_gamma(dev.emitter, 0.22);
    } else if safety == Safety::Caution && base_cat != Category::Caches {
        let warn = Phosphor::for_category(Category::Caches);
        emitter = emitter.lerp_to_gamma(warn.emitter, 0.18);
    }

    match depth {
        0 => (backing, emitter),
        1 => (
            backing.gamma_multiply(0.84),
            blend_white(emitter, 0.06).gamma_multiply(0.86),
        ),
        _ => (
            backing.gamma_multiply(0.72),
            blend_white(emitter, 0.12).gamma_multiply(0.72),
        ),
    }
}

impl Sunburst {
    pub(super) fn reset_navigation(&mut self) {
        self.animated_bytes.clear();
        self.reveal = if motion::animations_enabled() { 0.14 } else { 1.0 };
        self.last_arcs.clear();
    }

    pub(super) fn is_animating(&self) -> bool {
        !self.dissolving.is_empty() || !self.particles.is_empty()
    }

    #[cfg(test)]
    pub(super) fn test_counts(&self) -> (usize, usize, usize) {
        (self.last_arcs.len(), self.dissolving.len(), self.particles.len())
    }

    fn next_rand(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        ((x >> 40) as f32) / ((1u32 << 24) as f32)
    }

    pub(super) fn begin_dissolve(&mut self, deleted: &HashSet<PathBuf>) {
        if deleted.is_empty() || !motion::animations_enabled() {
            return;
        }
        let center = self.last_center;
        let matched: Vec<RenderedArc> = self
            .last_arcs
            .iter()
            .filter(|arc| {
                deleted.contains(&arc.path) || deleted.iter().any(|d| arc.path.starts_with(d))
            })
            .cloned()
            .collect();
        for arc in matched {
            let span = (arc.a1 - arc.a0).abs();
            if span < 0.005 {
                continue;
            }
            self.dissolving.push(DissolvingArc {
                a0: arc.a0,
                a1: arc.a1,
                r_in: arc.r_in,
                r_out: arc.r_out,
                emitter: arc.emitter,
                elapsed: 0.0,
                duration: 0.62,
            });
            let count = ((span / TAU) * 145.0).round().clamp(12.0, 50.0) as usize;
            let room = MAX_RING_PARTICLES.saturating_sub(self.particles.len());
            for _ in 0..count.min(room) {
                let a = arc.a0 + span * self.next_rand() - FRAC_PI_2;
                let r = arc.r_in + (arc.r_out - arc.r_in) * self.next_rand();
                let (sin_a, cos_a) = a.sin_cos();
                let dir = vec2(cos_a, sin_a);
                let tang = vec2(-sin_a, cos_a);
                let speed = 26.0 + 76.0 * self.next_rand();
                let drift = (self.next_rand() - 0.5) * 42.0;
                let max_life = 0.54 + 0.46 * self.next_rand();
                let size = 1.4 + 2.0 * self.next_rand();
                let phase = self.next_rand() * TAU;
                let spark_col = if self.next_rand() < 0.35 {
                    CLEAN_GOLD
                } else {
                    arc.emitter
                };
                self.particles.push(RingParticle {
                    pos: center + dir * r,
                    vel: dir * speed + tang * drift,
                    life: 0.0,
                    max_life,
                    size,
                    phase,
                    color: spark_col,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        entries: &[Entry],
        visible: &[usize],
        selected: &HashSet<PathBuf>,
        list_hovered: Option<usize>,
        active_cat: Option<Category>,
        scope_total: u64,
        scope_cleanable: u64,
        can_up: bool,
        is_scanning: bool,
        active: bool,
    ) -> (ChartAction, Option<usize>) {
        let time = ui.input(|i| i.time);
        let dt = self
            .last_time
            .map(|prev| ((time - prev) as f32).clamp(0.001, 0.05))
            .unwrap_or(1.0 / 60.0);
        self.last_time = Some(time);

        let anim_on = motion::animations_enabled();
        let mut needs_repaint = false;
        if anim_on && self.reveal < 0.999 {
            let rate = 1.0 - (-12.0 * dt).exp();
            self.reveal += (1.0 - self.reveal) * rate;
            if 1.0 - self.reveal < 0.002 {
                self.reveal = 1.0;
            } else {
                needs_repaint = true;
            }
        } else {
            self.reveal = 1.0;
        }

        if anim_on && is_scanning {
            self.scan_tail = 0.45;
        } else {
            self.scan_tail = (self.scan_tail - dt).max(0.0);
        }
        if self.scan_tail > 0.0 {
            self.scan_phase = (self.scan_phase + dt * 0.58).fract();
            needs_repaint = true;
        }

        let mut target_sum = 0.0_f64;
        for &idx in visible {
            let e = &entries[idx];
            let target = e.size.unwrap_or(0) as f64;
            target_sum += target;
            let cur = self.animated_bytes.entry(e.path.clone()).or_insert(target);
            if anim_on && (*cur - target).abs() > 128.0 {
                let rate = 1.0 - (-11.0 * dt).exp() as f64;
                *cur += (target - *cur) * rate;
                needs_repaint = true;
            } else {
                *cur = target;
            }
        }
        let hub_target = if scope_total > 0 {
            scope_total as f64
        } else {
            target_sum
        };
        if anim_on && (self.display_total - hub_target).abs() > 512.0 {
            let rate = 1.0 - (-11.0 * dt).exp() as f64;
            self.display_total += (hub_target - self.display_total) * rate;
            needs_repaint = true;
        } else {
            self.display_total = hub_target;
        }

        if !self.dissolving.is_empty() {
            self.dissolving.retain_mut(|d| {
                d.elapsed += dt;
                d.elapsed < d.duration
            });
            needs_repaint = true;
        }
        if !self.particles.is_empty() {
            let drag = (-2.1 * dt).exp();
            self.particles.retain_mut(|p| {
                p.life += dt;
                let curl = (p.life * 8.5 + p.phase).sin();
                p.vel = (p.vel + vec2(curl * 16.0 * dt, -14.0 * dt)) * drag;
                p.pos += p.vel * dt;
                p.life < p.max_life
            });
            needs_repaint = true;
        }

        let center = pos2(rect.center().x, rect.top() + 146.0);
        self.last_center = center;

        let arcs = self.build_arcs(entries, visible, active_cat);
        self.last_arcs = arcs.clone();

        let resp = ui.interact(
            rect,
            ui.id().with("sunburst_canvas"),
            if active { Sense::click() } else { Sense::hover() },
        );
        let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
        let mut chart_hovered_arc: Option<usize> = None;
        let mut hub_hovered = false;
        if let Some(pos) = pointer {
            let d = pos - center;
            let r = d.length();
            if r <= HUB_R {
                hub_hovered = true;
            } else if r <= CHASSIS_R + 4.0 {
                let angle = (d.y.atan2(d.x) + FRAC_PI_2).rem_euclid(TAU);
                for (i, arc) in arcs.iter().enumerate() {
                    if r >= arc.r_in - 1.5
                        && r <= arc.r_out + 4.0
                        && angle >= arc.a0
                        && angle <= arc.a1
                    {
                        chart_hovered_arc = Some(i);
                        break;
                    }
                }
            }
        }
        if active && (chart_hovered_arc.is_some() || (hub_hovered && can_up)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let synced_hover_entry = chart_hovered_arc.and_then(|i| arcs[i].entry_idx);
        let focus_entry = synced_hover_entry.or(list_hovered);
        let dim_t = motion::control(ui.ctx(), ui.id().with("sunburst_focus"), focus_entry.is_some());
        let pulse_amp = if anim_on {
            ((1.0 - self.reveal) + (self.scan_tail / 0.45) + 4.0 * dim_t * (1.0 - dim_t)).min(1.0)
        } else {
            0.0
        };
        let p = ui.painter();

        // Ambient phosphor outer glow halo matching the main Storage LED bar bloom.
        let halo_col = chart_hovered_arc
            .map(|i| arcs[i].emitter)
            .or_else(|| {
                focus_entry.and_then(|ei| {
                    arcs.iter()
                        .find(|a| a.depth == 0 && a.entry_idx == Some(ei))
                        .map(|a| a.emitter)
                })
            })
            .or_else(|| arcs.first().map(|a| a.emitter))
            .unwrap_or_else(|| Phosphor::for_category(active_cat.unwrap_or(Category::Apps)).emitter);
        p.circle_stroke(
            center,
            CHASSIS_R + 3.5,
            Stroke::new(9.0_f32, halo_col.gamma_multiply(0.055 + 0.045 * dim_t)),
        );
        p.circle_stroke(
            center,
            CHASSIS_R + 1.0,
            Stroke::new(3.5_f32, halo_col.gamma_multiply(0.09 + 0.06 * dim_t)),
        );

        // Recessed obsidian circular housing matching the main matrix glass cavity.
        p.circle_filled(center, CHASSIS_R, Color32::from_rgb(0x0E, 0x0F, 0x12));
        p.circle_filled(center, RING3_OUT + 1.5, EMPTY_BACKING);
        p.circle_stroke(
            center,
            RING1_OUT + 1.5,
            Stroke::new(1.0_f32, Color32::from_rgb(0x1C, 0x1D, 0x22)),
        );
        p.circle_stroke(
            center,
            RING2_OUT + 1.5,
            Stroke::new(1.0_f32, Color32::from_rgb(0x1C, 0x1D, 0x22)),
        );

        // 1. Deep phosphor backing arcs behind each active slice.
        for (i, arc) in arcs.iter().enumerate() {
            let is_direct_hot = chart_hovered_arc == Some(i)
                || (arc.depth == 0 && arc.entry_idx.is_some() && arc.entry_idx == list_hovered);
            let is_family_hot = focus_entry.is_some() && arc.entry_idx == focus_entry;
            let focus = if is_family_hot {
                1.0
            } else {
                1.0 - 0.66 * dim_t
            };
            let is_selected = selected.contains(&arc.path);
            let expand = if is_direct_hot {
                2.6
            } else if is_selected {
                1.6
            } else {
                0.0
            };
            let r_in = HUB_R + (arc.r_in - HUB_R) * self.reveal;
            let r_out = HUB_R + (arc.r_out + expand - HUB_R) * self.reveal;
            if r_out <= r_in + 0.5 {
                continue;
            }
            let back = EMPTY_BACKING
                .blend(arc.backing.gamma_multiply(focus))
                .blend(arc.emitter.gamma_multiply(if is_direct_hot {
                    0.18
                } else if is_selected {
                    0.12
                } else {
                    0.0
                }));
            paint_backing_sector(p, center, arc.a0, arc.a1, r_in, r_out, back);
        }

        // 2. Polar Phosphor LED Dot-Matrix across all 3 concentric rings (single batched Mesh).
        let scan_strength = {
            let t = (self.scan_tail / 0.45).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        paint_polar_leds(
            p,
            center,
            &arcs,
            selected,
            chart_hovered_arc,
            focus_entry,
            dim_t,
            self.reveal,
            pointer,
            time as f32,
            pulse_amp,
            self.scan_phase,
            scan_strength,
        );

        // 3. Crisp rim accents on hovered / selected / cleanable slices.
        for (i, arc) in arcs.iter().enumerate() {
            let is_direct_hot = chart_hovered_arc == Some(i)
                || (arc.depth == 0 && arc.entry_idx.is_some() && arc.entry_idx == list_hovered);
            let is_selected = selected.contains(&arc.path);
            if !is_direct_hot && !is_selected {
                continue;
            }
            let expand = if is_direct_hot { 2.6 } else { 1.6 };
            let r_in = HUB_R + (arc.r_in - HUB_R) * self.reveal;
            let r_out = HUB_R + (arc.r_out + expand - HUB_R) * self.reveal;
            if r_out <= r_in + 0.5 {
                continue;
            }
            let rim = if is_selected {
                blend_white(arc.emitter, 0.72).gamma_multiply(0.95)
            } else {
                blend_white(arc.emitter, 0.55).gamma_multiply(0.85)
            };
            paint_sector_rim(p, center, arc.a0, arc.a1, r_in, r_out, rim, 1.4_f32);
        }

        // 4. Outer anisotropic beveled glass rim matching glass_ui.wgsl + shaders.wgsl.
        paint_beveled_glass_rim(p, center, CHASSIS_R, pointer);

        // 5. Dissolving arcs (warm gold-amber cleanup brush -> smooth collapse) & dust sparks.
        for d in &self.dissolving {
            let t = (d.elapsed / d.duration).clamp(0.0, 1.0);
            let shrink = 1.0 - t * t;
            let mid = (d.a0 + d.a1) * 0.5;
            let half = (d.a1 - d.a0) * 0.5 * shrink;
            let r_out = d.r_in + (d.r_out - d.r_in) * shrink;
            if half > 0.002 && r_out > d.r_in + 0.5 {
                let flash = (1.0 - t / 0.28).clamp(0.0, 1.0);
                let col = d
                    .emitter
                    .lerp_to_gamma(CLEAN_GOLD, 0.65)
                    .lerp_to_gamma(CLEAN_HOT, 0.72 * flash)
                    .gamma_multiply(1.0 - t);
                paint_backing_sector(p, center, mid - half, mid + half, d.r_in, r_out, col);
                paint_sector_rim(
                    p,
                    center,
                    mid - half,
                    mid + half,
                    d.r_in,
                    r_out,
                    CLEAN_HOT.gamma_multiply((1.0 - t) * 0.9),
                    1.4_f32,
                );
            }
        }

        for pt in &self.particles {
            let t = (pt.life / pt.max_life).clamp(0.0, 1.0);
            let fade = (1.0 - t).powf(1.5);
            let hot = (1.0 - t * 3.0).clamp(0.0, 1.0);
            let glow = pt.color.gamma_multiply(0.28 * fade);
            let core = blend_white(pt.color, 0.75 * hot).gamma_multiply(0.95 * fade);
            p.circle_filled(pt.pos, pt.size * 2.3, glow);
            p.circle_filled(pt.pos, pt.size * (0.7 + 0.3 * (1.0 - t)), core);
        }

        // 6. Real wgpu Liquid Glass Center Hub (circular CapsulePill lens).
        let hub_hot =
            motion::control(ui.ctx(), ui.id().with("hub_hot"), active && hub_hovered && can_up);
        let hub_press = motion::control(
            ui.ctx(),
            ui.id().with("hub_press"),
            active && hub_hovered && can_up && resp.is_pointer_button_down_on(),
        );
        let hub_scale = 1.0 - 0.03 * hub_press;
        let hub_rect = Rect::from_center_size(center, Vec2::splat(HUB_R * 2.0 * hub_scale));
        paint_glass(
            ui,
            hub_rect,
            GlassSpec {
                mode: GlassMode::CapsulePill,
                corner_radius: HUB_R * hub_scale,
                bevel: 5.0,
                dispersion: 1.0,
                press: hub_press,
                hover: hub_hot,
                tint: Color32::from_rgb(0x14, 0x15, 0x19)
                    .lerp_to_gamma(Color32::from_rgb(0x20, 0x22, 0x29), hub_hot),
                tint_opacity: 0.84,
                rim: Color32::from_white_alpha((120.0 + 70.0 * hub_hot) as u8),
                backdrop_a: Color32::from_rgb(0x0D, 0x0E, 0x11),
                backdrop_b: halo_col.gamma_multiply(0.22 + 0.14 * dim_t),
                backdrop_split: 0.45,
                focus: if hub_hot > 0.05 {
                    SYSTEM_BLUE.gamma_multiply(0.55 * hub_hot)
                } else {
                    Color32::TRANSPARENT
                },
                alpha: 1.0,
            },
        );

        let active_arc = chart_hovered_arc.map(|i| &arcs[i]).or_else(|| {
            list_hovered.and_then(|ei| arcs.iter().find(|a| a.depth == 0 && a.entry_idx == Some(ei)))
        });
        if hub_hovered && can_up {
            p.text(
                center - vec2(0.0, 8.0),
                Align2::CENTER_CENTER,
                "Back",
                bold_font(13.5),
                Color32::WHITE,
            );
            p.text(
                center + vec2(0.0, 10.0),
                Align2::CENTER_CENTER,
                "Up one level",
                reg_font(10.0),
                SECONDARY_LABEL,
            );
        } else if let Some(arc) = active_arc {
            let pct = if self.display_total > 0.0 {
                ((arc.bytes as f64 / self.display_total) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            paint_line(
                p,
                center - vec2(0.0, 15.0),
                Align2::CENTER_CENTER,
                &arc.name,
                bold_font(10.5),
                Color32::from_gray(224),
                HUB_R * 1.64,
            );
            p.text(
                center + vec2(0.0, 1.0),
                Align2::CENTER_CENTER,
                size_label(arc.bytes),
                bold_font(14.0),
                Color32::WHITE,
            );
            let sub = if arc.safety == Safety::Cleanable {
                format!("{pct:.0}% · Cleanable")
            } else if arc.safety.is_protected() {
                format!("{pct:.0}% · Protected")
            } else {
                format!("{pct:.1}% of view")
            };
            let sub_col = if arc.safety == Safety::Cleanable {
                SYSTEM_GREEN
            } else if arc.safety.is_protected() {
                SYSTEM_RED.lerp_to_gamma(Color32::WHITE, 0.25)
            } else {
                SECONDARY_LABEL
            };
            paint_line(
                p,
                center + vec2(0.0, 17.0),
                Align2::CENTER_CENTER,
                &sub,
                reg_font(9.5),
                sub_col,
                HUB_R * 1.64,
            );
        } else {
            p.text(
                center - vec2(0.0, 8.0),
                Align2::CENTER_CENTER,
                size_label(self.display_total.round().max(0.0) as u64),
                bold_font(14.5),
                Color32::WHITE,
            );
            let (sub, col) = if scope_cleanable > 0 {
                (format!("{} cleanable", size_label(scope_cleanable)), SYSTEM_GREEN)
            } else {
                (
                    format!("{} items", format_count(visible.len() as u64)),
                    SECONDARY_LABEL,
                )
            };
            paint_line(
                p,
                center + vec2(0.0, 11.0),
                Align2::CENTER_CENTER,
                &sub,
                reg_font(9.8),
                col,
                HUB_R * 1.66,
            );
        }

        // Compact phosphor legend under the circular lens.
        let ly = rect.bottom() - 12.0;
        let items = [
            (SYSTEM_GREEN, "Cleanable"),
            (SYSTEM_BLUE, "Selected"),
            (SYSTEM_RED, "Protected"),
        ];
        let mut lx = center.x - 102.0;
        for (col, lbl) in items {
            p.circle_filled(pos2(lx, ly), 3.2, col);
            let r = p.text(
                pos2(lx + 7.0, ly),
                Align2::LEFT_CENTER,
                lbl,
                reg_font(10.4),
                SECONDARY_LABEL,
            );
            lx = r.right() + 13.0;
        }

        if needs_repaint {
            ui.ctx().request_repaint();
        }

        let mut action = ChartAction::None;
        if active && resp.clicked() {
            if hub_hovered && can_up {
                action = ChartAction::NavigateUp;
            } else if let Some(idx) = chart_hovered_arc {
                let arc = &arcs[idx];
                if arc.is_navigable {
                    action = ChartAction::OpenDir(arc.path.clone());
                } else if let Some(vis) = arc.vis_idx {
                    action = ChartAction::ToggleFile(vis);
                }
            }
        }
        (action, synced_hover_entry)
    }

    fn build_arcs(
        &self,
        entries: &[Entry],
        visible: &[usize],
        active_cat: Option<Category>,
    ) -> Vec<RenderedArc> {
        let mut weighted: Vec<(usize, usize, f64)> = visible
            .iter()
            .enumerate()
            .filter_map(|(vis_idx, &entry_idx)| {
                let e = &entries[entry_idx];
                let b = self
                    .animated_bytes
                    .get(&e.path)
                    .copied()
                    .unwrap_or_else(|| e.size.unwrap_or(0) as f64);
                (b > 0.0).then_some((vis_idx, entry_idx, b))
            })
            .collect();
        let total: f64 = weighted.iter().map(|(_, _, b)| *b).sum();
        if total <= 0.0 {
            return Vec::new();
        }
        weighted.sort_by(|a, b| b.2.total_cmp(&a.2));

        let mut major = Vec::new();
        let mut other_bytes = 0.0_f64;
        let mut other_count = 0usize;
        for (pos, (vis_idx, entry_idx, b)) in weighted.into_iter().enumerate() {
            if pos < 14 && (b / total >= 0.008 || pos < 6) {
                major.push((vis_idx, entry_idx, b));
            } else {
                other_bytes += b;
                other_count += 1;
            }
        }

        let mut arcs = Vec::with_capacity(major.len() * 4);
        let gap = if major.len() + usize::from(other_bytes > 0.0) > 1 {
            0.016_f32
        } else {
            0.0
        };
        let mut cursor = 0.0_f32;
        let total_slices = major.len() + usize::from(other_bytes > 0.0);

        for (slot, (vis_idx, entry_idx, b)) in major.into_iter().enumerate() {
            let e = &entries[entry_idx];
            let span = ((b / total) as f32 * TAU).max(0.025);
            let a0 = cursor;
            let a1 = (cursor + span - gap).min(TAU);
            cursor = (cursor + span).min(TAU);
            if a1 <= a0 + 0.004 {
                continue;
            }
            let (backing, emitter) =
                slice_phosphor(active_cat, e.icon_cat, slot, total_slices, 0, e.safety);
            arcs.push(RenderedArc {
                path: e.path.clone(),
                name: e.name.clone(),
                bytes: e.size.unwrap_or(b as u64),
                depth: 0,
                vis_idx: Some(vis_idx),
                entry_idx: Some(entry_idx),
                slot,
                is_navigable: e.is_navigable(),
                safety: e.safety,
                a0,
                a1,
                r_in: RING1_IN,
                r_out: RING1_OUT,
                backing,
                emitter,
            });

            if !e.children.is_empty() && a1 - a0 >= 0.05 {
                let child_total: u64 = e.children.iter().map(|c| c.bytes).sum();
                let denom = (e.size.unwrap_or(child_total).max(child_total)).max(1) as f64;
                let mut c_cur = a0;
                let c_gap = 0.008_f32;
                for (ci, child) in e.children.iter().take(8).enumerate() {
                    if child.bytes == 0 {
                        continue;
                    }
                    let c_span = (a1 - a0) * (child.bytes as f64 / denom) as f32;
                    let ca0 = c_cur;
                    let ca1 = (c_cur + c_span - c_gap).min(a1);
                    c_cur = (c_cur + c_span).min(a1);
                    if ca1 <= ca0 + 0.015 {
                        continue;
                    }
                    let (c_back, c_emit) = slice_phosphor(
                        active_cat,
                        e.icon_cat,
                        slot + ci,
                        e.children.len().max(2),
                        1,
                        child.safety,
                    );
                    arcs.push(RenderedArc {
                        path: child.path.clone(),
                        name: child.name.clone(),
                        bytes: child.bytes,
                        depth: 1,
                        vis_idx: None,
                        entry_idx: Some(entry_idx),
                        slot: slot * 8 + ci,
                        is_navigable: child.is_dir,
                        safety: child.safety,
                        a0: ca0,
                        a1: ca1,
                        r_in: RING2_IN,
                        r_out: RING2_OUT,
                        backing: c_back,
                        emitter: c_emit,
                    });

                    if !child.children.is_empty() && ca1 - ca0 >= 0.04 {
                        let g_total: u64 = child.children.iter().map(|g| g.bytes).sum();
                        let g_denom = child.bytes.max(g_total).max(1) as f64;
                        let mut g_cur = ca0;
                        for (gi, grand) in child.children.iter().take(6).enumerate() {
                            if grand.bytes == 0 {
                                continue;
                            }
                            let g_span = (ca1 - ca0) * (grand.bytes as f64 / g_denom) as f32;
                            let ga0 = g_cur;
                            let ga1 = (g_cur + g_span - 0.006_f32).min(ca1);
                            g_cur = (g_cur + g_span).min(ca1);
                            if ga1 <= ga0 + 0.012 {
                                continue;
                            }
                            let (g_back, g_emit) = slice_phosphor(
                                active_cat,
                                e.icon_cat,
                                slot + ci + gi,
                                child.children.len().max(2),
                                2,
                                grand.safety,
                            );
                            arcs.push(RenderedArc {
                                path: grand.path.clone(),
                                name: grand.name.clone(),
                                bytes: grand.bytes,
                                depth: 2,
                                vis_idx: None,
                                entry_idx: Some(entry_idx),
                                slot: slot * 16 + ci * 4 + gi,
                                is_navigable: grand.is_dir,
                                safety: grand.safety,
                                a0: ga0,
                                a1: ga1,
                                r_in: RING3_IN,
                                r_out: RING3_OUT,
                                backing: g_back,
                                emitter: g_emit,
                            });
                        }
                    }
                }
            }
        }

        if other_bytes > 0.0 && cursor < TAU - 0.02 {
            let a0 = cursor;
            let a1 = (TAU - gap).max(a0 + 0.01);
            let silver = Phosphor::for_category(Category::Trash);
            arcs.push(RenderedArc {
                path: PathBuf::new(),
                name: format!("Other ({other_count} items)"),
                bytes: other_bytes.round() as u64,
                depth: 0,
                vis_idx: None,
                entry_idx: None,
                slot: total_slices,
                is_navigable: false,
                safety: Safety::Normal,
                a0,
                a1,
                r_in: RING1_IN,
                r_out: RING1_OUT,
                backing: silver.backing.gamma_multiply(0.75),
                emitter: silver.emitter.gamma_multiply(0.68),
            });
        }
        arcs
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_polar_leds(
    painter: &egui::Painter,
    center: Pos2,
    arcs: &[RenderedArc],
    selected: &HashSet<PathBuf>,
    chart_hovered_arc: Option<usize>,
    focus_entry: Option<usize>,
    dim_t: f32,
    reveal: f32,
    pointer: Option<Pos2>,
    time: f32,
    pulse_amp: f32,
    scan_phase: f32,
    scan_strength: f32,
) {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    const RINGS: [(u8, f32, f32, usize, usize, f32); 3] = [
        (0, RING1_IN, RING1_OUT, 5, 92, 1.35),
        (1, RING2_IN, RING2_OUT, 3, 108, 1.15),
        (2, RING3_IN, RING3_OUT, 2, 124, 1.05),
    ];

    let mut mesh = Mesh::default();
    let total_cells = 5 * 92 + 3 * 108 + 2 * 124;
    mesh.vertices.reserve(total_cells * 4);
    mesh.indices.reserve(total_cells * 6);

    let scan_angle = scan_phase * TAU;

    for (depth, r_in_base, r_out_base, rows, cols, half_side) in RINGS {
        let depth_arcs: Vec<(usize, &RenderedArc)> = arcs
            .iter()
            .enumerate()
            .filter(|(_, a)| a.depth == depth)
            .collect();
        let mut cursor = 0usize;

        for col in 0..cols {
            let a = (col as f32 + 0.5) / cols as f32 * TAU;
            while cursor < depth_arcs.len() && depth_arcs[cursor].1.a1 < a {
                cursor += 1;
            }
            let owner = depth_arcs
                .get(cursor)
                .filter(|(_, arc)| a >= arc.a0 && a <= arc.a1)
                .copied();

            let theta = a - FRAC_PI_2;
            let (sin_a, cos_a) = theta.sin_cos();
            let dir = vec2(cos_a, sin_a);
            let tang = vec2(-sin_a, cos_a);

            // Angular distance behind the clockwise blue radar scan head.
            let scan_d = (scan_angle - a).rem_euclid(TAU);

            for row in 0..rows {
                let r_frac = (row as f32 + 0.5) / rows as f32;
                let (r_in, r_out, color) = if let Some((arc_idx, arc)) = owner {
                    let is_direct_hot = chart_hovered_arc == Some(arc_idx)
                        || (arc.depth == 0
                            && arc.entry_idx.is_some()
                            && arc.entry_idx == focus_entry
                            && chart_hovered_arc.is_none());
                    let is_family_hot = focus_entry.is_some() && arc.entry_idx == focus_entry;
                    let is_selected = selected.contains(&arc.path);
                    let focus = if is_family_hot {
                        1.0
                    } else {
                        1.0 - 0.66 * dim_t
                    };
                    let expand = if is_direct_hot {
                        2.6
                    } else if is_selected {
                        1.6
                    } else {
                        0.0
                    };
                    let r_in = HUB_R + (r_in_base - HUB_R) * reveal;
                    let r_out = HUB_R + (r_out_base + expand - HUB_R) * reveal;
                    let r = r_in + (r_out - r_in) * r_frac;
                    let cell_pos = center + dir * r;

                    let seed = (arc.slot as u32).wrapping_add((depth as u32) * 31);
                    let sample = lattice_byte(col as i32, row as i32, seed);
                    let noise = sample as f32 / 255.0;
                    let threshold = BAYER[row % 4][(col + arc.slot) % 4] as f32;
                    let mut level = if row == 0 || row + 1 == rows {
                        10.8
                    } else {
                        7.6 - 1.2 * (r_frac - 0.5).abs()
                    };
                    if is_direct_hot {
                        level += 2.2;
                    } else if is_selected {
                        level += 1.4;
                    }
                    let variation = (noise - 0.5) * 4.8;
                    let lit = (level - threshold + variation).clamp(0.0, 1.0);
                    let flicker = if pulse_amp > 0.0 && lit > 0.0 {
                        0.04 * pulse_amp * (time * 1.6 + noise * TAU).sin()
                    } else {
                        0.0
                    };
                    let mut intensity =
                        0.12 + 0.06 * noise + lit * (0.70 + 0.16 * noise + flicker);
                    let sparkle = lattice_byte(col as i32, row as i32, seed + 47) as f32 / 255.0;
                    let mut white = ((sparkle - 0.91) / 0.09).max(0.0) * 0.72;
                    intensity = intensity.max((sparkle - 0.985) * 65.0);
                    if is_direct_hot {
                        intensity += 0.18;
                        white += 0.14;
                    } else if is_selected {
                        intensity += 0.12;
                        white += 0.10;
                    }
                    if let Some(ptr) = pointer {
                        let glow = (1.0 - ptr.distance(cell_pos) / GLOW_RADIUS)
                            .max(0.0)
                            .powi(2);
                        white += glow * 0.42;
                        intensity += glow * 0.36;
                    }
                    let strength = focus * (1.0 + 0.22 * f32::from(is_direct_hot));
                    let back = EMPTY_BACKING.blend(arc.backing.gamma_multiply(focus));
                    let light = blend_white(arc.emitter, white)
                        .gamma_multiply((intensity * strength).min(1.0));
                    let mut col_out = back.blend(light);
                    if scan_strength > 0.001 {
                        col_out = apply_scan_beam(col_out, scan_d, scan_strength, noise);
                    }
                    (r_in, r_out, col_out)
                } else {
                    let mut col_out = EMPTY_DOT;
                    if scan_strength > 0.001 {
                        let noise = lattice_byte(col as i32, row as i32, depth as u32) as f32 / 255.0;
                        col_out = apply_scan_beam(col_out, scan_d, scan_strength, noise);
                    }
                    (r_in_base, r_out_base, col_out)
                };

                let r = r_in + (r_out - r_in) * r_frac;
                let cell_pos = center + dir * r;
                let u = tang * half_side;
                let v = dir * half_side;
                let base = mesh.vertices.len() as u32;
                mesh.vertices.push(Vertex {
                    pos: cell_pos - u - v,
                    uv: WHITE_UV,
                    color,
                });
                mesh.vertices.push(Vertex {
                    pos: cell_pos + u - v,
                    uv: WHITE_UV,
                    color,
                });
                mesh.vertices.push(Vertex {
                    pos: cell_pos + u + v,
                    uv: WHITE_UV,
                    color,
                });
                mesh.vertices.push(Vertex {
                    pos: cell_pos - u + v,
                    uv: WHITE_UV,
                    color,
                });
                mesh.indices
                    .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
    }
    painter.add(Shape::mesh(mesh));
}

fn apply_scan_beam(base: Color32, scan_d: f32, strength: f32, noise: f32) -> Color32 {
    let crest = (-110.0 * scan_d * scan_d).exp();
    let wake = if scan_d < 1.65 {
        (-2.6 * scan_d).exp() * (0.28 + 0.55 * noise)
    } else {
        0.0
    };
    let mut out = base;
    if wake > 0.01 {
        out = out.blend(SCAN_BLUE.gamma_multiply((wake * 0.72 * strength).min(1.0)));
    }
    if crest > 0.01 {
        out = out.blend(SCAN_CREST.gamma_multiply((crest * 0.88 * strength).min(1.0)));
    }
    out
}

fn paint_beveled_glass_rim(painter: &egui::Painter, center: Pos2, radius: f32, pointer: Option<Pos2>) {
    // Base hairline bezel
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(1.2_f32, Color32::from_white_alpha(28)),
    );
    // Anisotropic top-left overhead Fresnel sheen + subtle bottom-right counter-sheen
    let steps = 72usize;
    let key_dir = vec2(-0.35, -0.94).normalized();
    let fill_dir = vec2(0.35, 0.94).normalized();
    for i in 0..steps {
        let a0 = (i as f32 / steps as f32) * TAU;
        let a1 = ((i + 1) as f32 / steps as f32) * TAU;
        let am = 0.5 * (a0 + a1);
        let dir = vec2(am.cos(), am.sin());
        let top = dir.dot(key_dir).max(0.0).powf(2.0);
        let bot = dir.dot(fill_dir).max(0.0).powf(2.6);
        let mut luma = 0.24 * top + 0.08 * bot;
        if let Some(ptr) = pointer {
            let pt = center + dir * radius;
            let cursor = (1.0 - pt.distance(ptr) / 68.0).max(0.0).powi(2);
            luma += 0.34 * cursor;
        }
        if luma <= 0.015 {
            continue;
        }
        let p0 = center + vec2(a0.cos(), a0.sin()) * radius;
        let p1 = center + vec2(a1.cos(), a1.sin()) * radius;
        painter.line_segment(
            [p0, p1],
            Stroke::new(1.2_f32, Color32::from_white_alpha((luma.min(0.75) * 255.0) as u8)),
        );
    }
}

fn paint_backing_sector(
    painter: &egui::Painter,
    center: Pos2,
    a0: f32,
    a1: f32,
    r_in: f32,
    r_out: f32,
    fill: Color32,
) {
    let span = (a1 - a0).abs();
    if span < 0.002 || r_out <= r_in {
        return;
    }
    let steps = ((span / 0.085).ceil() as usize).clamp(2, 72);
    let inner_col = fill.gamma_multiply(0.82);
    let mut mesh = Mesh::default();
    mesh.vertices.reserve((steps + 1) * 2);
    mesh.indices.reserve(steps * 6);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = a0 + span * t - FRAC_PI_2;
        let (sin_a, cos_a) = angle.sin_cos();
        let dir = vec2(cos_a, sin_a);
        mesh.vertices.push(Vertex {
            pos: center + dir * r_in,
            uv: WHITE_UV,
            color: inner_col,
        });
        mesh.vertices.push(Vertex {
            pos: center + dir * r_out,
            uv: WHITE_UV,
            color: fill,
        });
        if i > 0 {
            let base = (i * 2) as u32;
            mesh.indices.extend_from_slice(&[
                base - 2,
                base - 1,
                base + 1,
                base - 2,
                base + 1,
                base,
            ]);
        }
    }
    painter.add(Shape::mesh(mesh));
}

fn paint_sector_rim(
    painter: &egui::Painter,
    center: Pos2,
    a0: f32,
    a1: f32,
    r_in: f32,
    r_out: f32,
    rim: Color32,
    rim_w: f32,
) {
    let span = (a1 - a0).abs();
    if span < 0.002 || r_out <= r_in {
        return;
    }
    let steps = ((span / 0.085).ceil() as usize).clamp(2, 72);
    let mut outer_pts = Vec::with_capacity(steps + 1);
    let mut inner_pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = a0 + span * t - FRAC_PI_2;
        let (sin_a, cos_a) = angle.sin_cos();
        let dir = vec2(cos_a, sin_a);
        inner_pts.push(center + dir * r_in);
        outer_pts.push(center + dir * r_out);
    }
    let mut border = outer_pts;
    border.extend(inner_pts.into_iter().rev());
    painter.add(Shape::closed_line(border, Stroke::new(rim_w, rim)));
}
