use super::{compute_segment_spans, lattice_byte, BAR_COLS, BAR_ROWS};
use crate::model::Category;
use eframe::egui::Color32;

// Display order is independent of the indices used by the scanner and legend.
pub(super) const ORDER: [Category; 9] = [
    Category::Apps,
    Category::Developer,
    Category::Media,
    Category::Documents,
    Category::SocialBrowser,
    Category::Installers,
    Category::Trash,
    Category::Caches,
    Category::SystemData,
];

pub(super) fn disk_spans(bytes: &[f64; 9], total_bytes: u64) -> [(f32, f32); 9] {
    let ordered = ORDER.map(|cat| bytes[cat.index()]);
    let spans = compute_segment_spans(&ordered, total_bytes, BAR_COLS);
    let mut by_category = [(0.0, 0.0); 9];
    for (cat, span) in ORDER.into_iter().zip(spans) {
        by_category[cat.index()] = span;
    }
    by_category
}

// Blend the current hover transitions in one layout. Normally the neighbours
// supply the extra width. On nearly empty drives keep at least half of each
// neighbour and let the lens extend into free space until the pointer leaves.
pub(super) fn magnify(spans: &mut [(f32, f32); 9], amounts: [f32; 9], target: f32) -> f32 {
    let used = spans.iter().map(|&(_, end)| end).fold(0.0_f32, f32::max);
    let mut extra = [0.0; 9];
    let mut shrink = 0.0;
    let mut overflow = 0.0;
    for (i, &(start, end)) in spans.iter().enumerate() {
        let width = end - start;
        let expansion = amounts[i];
        if width <= 0.0 || width >= target || expansion <= 0.0 {
            continue;
        }
        let gain = (target - width) * expansion;
        let available = used - width;
        let share = gain / available.max(2.0 * (target - width));
        overflow += (target - width - 0.5 * available).max(0.0) * expansion;
        shrink += share;
        extra[i] = gain + width * share;
    }
    if shrink == 0.0 {
        return used;
    }

    let mut offset = 0.0;
    let mut cursor = 0.0;
    for cat in ORDER {
        let i = cat.index();
        let start = cursor;
        offset += extra[i];
        cursor = if spans[i].1 == used {
            used + overflow
        } else {
            spans[i].1 * (1.0 - shrink) + offset
        };
        spans[i] = (start, cursor);
    }
    cursor
}

// Resolve crowded targets from both directions so a cluster of tiny categories
// borrows space from its immediate neighbours, never from the free portion.
pub(super) fn hit_spans(spans: &[(f32, f32); 9], used: f32, min_width: f32) -> [(f32, f32); 9] {
    let mut hits = [(0.0, 0.0); 9];
    let mut count = spans.iter().filter(|&&(start, end)| end > start).count();
    let width = min_width.min(used / count.max(1) as f32);
    let mut forward = 0.0;
    for cat in ORDER {
        let i = cat.index();
        let (start, end) = spans[i];
        if end > start {
            hits[i].0 = forward;
            forward = end.max(forward + width);
        }
    }

    let mut backward = used;
    let mut right = used;
    for cat in ORDER.into_iter().rev() {
        let i = cat.index();
        let (start, end) = spans[i];
        if end > start {
            count -= 1;
            backward = start.min(backward - width);
            let middle = 0.5 * (hits[i].0 + backward);
            let left = middle.min(right - width).max(count as f32 * width);
            hits[i] = (left, right);
            right = left;
        }
    }
    hits
}

// A boundary can pass through a cell. Its two parts are clipped to their panels.
pub(super) fn dot_columns((start, end): (f32, f32)) -> std::ops::Range<usize> {
    if end <= start {
        return 0..0;
    }
    // Projection and magnification can round the right edge past the last LED.
    (start.floor() as usize).min(BAR_COLS)..(end.ceil() as usize).min(BAR_COLS)
}

pub(crate) struct Phosphor {
    pub backing: Color32,
    pub emitter: Color32,
    // Local samples of the number of lit cells per 4x4 tile, from top to bottom.
    density: [[u8; 4]; 6],
}

impl Phosphor {
    pub fn for_category(category: Category) -> Self {
        let (backing, emitter, density) = match category {
            Category::Apps => (
                [14, 34, 62],
                [64, 156, 255],
                [
                    [9, 9, 9, 9],
                    [8, 9, 9, 7],
                    [6, 6, 8, 6],
                    [2, 4, 6, 6],
                    [4, 5, 6, 7],
                    [7, 6, 4, 5],
                ],
            ),
            Category::Developer => (
                [15, 44, 26],
                [64, 224, 118],
                [
                    [8, 7, 6, 7],
                    [7, 6, 5, 7],
                    [6, 4, 3, 5],
                    [5, 4, 6, 4],
                    [3, 5, 3, 4],
                    [2, 2, 1, 2],
                ],
            ),
            Category::Media => (
                [54, 20, 34],
                [255, 86, 128],
                [
                    [2, 2, 2, 1],
                    [3, 2, 2, 2],
                    [5, 7, 6, 4],
                    [6, 7, 6, 4],
                    [1, 1, 1, 0],
                    [1, 0, 0, 0],
                ],
            ),
            Category::Documents => (
                [40, 24, 56],
                [196, 110, 248],
                [
                    [6, 8, 9, 9],
                    [3, 4, 6, 8],
                    [1, 1, 1, 1],
                    [0, 0, 0, 0],
                    [1, 2, 3, 2],
                    [2, 6, 8, 7],
                ],
            ),
            Category::SocialBrowser => (
                [16, 40, 52],
                [100, 218, 255],
                [
                    [10, 9, 7, 6],
                    [7, 5, 4, 3],
                    [1, 0, 0, 0],
                    [0, 0, 0, 0],
                    [1, 0, 0, 0],
                    [1, 0, 0, 0],
                ],
            ),
            Category::Installers => (
                [48, 39, 14],
                [255, 220, 54],
                [
                    [1, 1, 1, 4],
                    [4, 2, 1, 1],
                    [0, 1, 2, 1],
                    [0, 0, 1, 0],
                    [0, 0, 0, 0],
                    [0, 0, 0, 0],
                ],
            ),
            Category::Trash => (
                [32, 33, 37],
                [190, 196, 206],
                [
                    [2, 3, 3, 3],
                    [0, 0, 0, 0],
                    [0, 0, 0, 1],
                    [0, 1, 1, 1],
                    [0, 1, 0, 0],
                    [0, 0, 0, 0],
                ],
            ),
            Category::Caches => (
                [50, 31, 14],
                [255, 168, 46],
                [
                    [2, 1, 2, 4],
                    [0, 1, 2, 3],
                    [2, 3, 3, 3],
                    [2, 2, 2, 3],
                    [0, 1, 2, 4],
                    [0, 0, 2, 6],
                ],
            ),
            Category::SystemData => (
                [58, 21, 22],
                [255, 88, 78],
                [
                    [6, 7, 10, 11],
                    [2, 4, 6, 8],
                    [2, 1, 2, 5],
                    [4, 4, 5, 7],
                    [5, 7, 8, 9],
                    [8, 9, 10, 9],
                ],
            ),
        };
        Self {
            backing: Color32::from_rgb(backing[0], backing[1], backing[2]),
            emitter: Color32::from_rgb(emitter[0], emitter[1], emitter[2]),
            density,
        }
    }

    // All LEDs in this column use the same horizontal interpolation. Compute
    // the six density samples once, then interpolate vertically for each row.
    pub(super) fn column(&self, fraction: f32, width: f32) -> PhosphorColumn {
        let x = (fraction * 4.0 - 0.5).clamp(0.0, 3.0);
        let ix = (x as usize).min(2);
        let levels = self.density.map(|row| {
            let a = row[ix] as f32;
            let b = row[ix + 1] as f32;
            a + (b - a) * (x - ix as f32)
        });
        PhosphorColumn {
            levels,
            width_factor: (width / 8.0).clamp(0.0, 1.0),
        }
    }
}

pub(super) struct PhosphorColumn {
    levels: [f32; 6],
    width_factor: f32,
}

/// Lattice noise has exactly 256 phases. Evaluate each sine on first use
/// in this frame and keep each panel's amplitude independent.
pub(super) struct Pulse {
    phase: f32,
    samples: [Option<f32>; 256],
}

impl Pulse {
    pub fn new(time: f32) -> Self {
        Self {
            phase: time * 1.4,
            samples: [None; 256],
        }
    }

    fn sample(&mut self, index: u8, noise: f32) -> f32 {
        *self.samples[index as usize]
            .get_or_insert_with(|| (self.phase + noise * std::f32::consts::TAU).sin())
    }
}

impl PhosphorColumn {
    pub fn intensity(
        &self,
        row: usize,
        col: usize,
        seed: usize,
        pulse: &mut Pulse,
        pulse_amp: f32,
    ) -> f32 {
        const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let y = ((row as f32 - 1.0) * 5.0 / (BAR_ROWS - 4) as f32).clamp(0.0, 5.0);
        let iy = (y as usize).min(4);
        let top = self.levels[iy];
        let mut level = top + (self.levels[iy + 1] - top) * (y - iy as f32);
        // Narrow panels flatten to a uniform fill so they span the full bar height.
        level = 7.0 + (level - 7.0) * self.width_factor;
        if row == 0 || row + 1 == BAR_ROWS {
            level = 11.0;
        } else if row + 2 == BAR_ROWS {
            level = level.max(4.0);
        }
        // Jitter the ordered thresholds locally so wider panels retain clusters
        // without repeating full stripes. Keep the pattern stable across frames.
        let sample = lattice_byte(col as i32, row as i32, seed as u32);
        let noise = sample as f32 / 255.0;
        let threshold = BAYER[row % 4][(col + seed) % 4] as f32;
        let variation = (noise - 0.5) * 5.0 * (level * 0.4).min(1.0);
        let lit = (level - threshold + variation).clamp(0.0, 1.0);
        let flicker = if pulse_amp > 0.0 && lit > 0.0 {
            0.035 * pulse_amp * pulse.sample(sample, noise)
        } else {
            0.0
        };
        0.085 + 0.05 * noise + lit * (0.71 + 0.15 * noise + flicker)
    }
}
