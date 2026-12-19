use crate::model::Category;
use eframe::egui;
use std::cell::Cell;
use std::f32::consts::PI;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
};

// SwiftUI / Apple HIG Spring presets:
// - snappy: response = 0.24s, critically damped (zeta = 1.0)
// - smooth: response = 0.30s, critically damped (zeta = 1.0)
const SNAPPY_OMEGA: f32 = 2.0 * PI / 0.24;
const SMOOTH_OMEGA: f32 = 2.0 * PI / 0.30;
const CONTROL_SETTLE_SECS: f32 = 0.36;
const TRANSITION_SETTLE_SECS: f64 = 0.48;
const SPRING_EPS_POS: f32 = 0.001;
const SPRING_EPS_VEL: f32 = 0.005;

thread_local! {
    static ANIMATIONS_ENABLED: Cell<bool> = const { Cell::new(true) };
    static NEXT_MOTION_CHECK: Cell<f64> = const { Cell::new(0.0) };
    static FRAME_TIME: Cell<f64> = const { Cell::new(0.0) };
    static REPAINT_REQUESTED: Cell<bool> = const { Cell::new(false) };
}

// The Windows preference changes rarely, including during continuous scans.
pub(super) fn begin_frame(time: f64) {
    FRAME_TIME.set(time);
    REPAINT_REQUESTED.set(false);
    if time < NEXT_MOTION_CHECK.get() {
        return;
    }
    NEXT_MOTION_CHECK.set(time + 0.5);
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ANIMATIONS_ENABLED.set(ok == 0 || enabled != 0);
}

pub(super) fn animations_enabled() -> bool {
    ANIMATIONS_ENABLED.get()
}

// Analytical critically damped unit step: x(t) = 1 - (1 + omega * t) * exp(-omega * t).
fn critically_damped_step(elapsed: f32, omega: f32) -> f32 {
    if elapsed <= 0.0 {
        return 0.0;
    }
    let wt = omega * elapsed;
    (1.0 - (1.0 + wt) * (-wt).exp()).clamp(0.0, 1.0)
}

pub(super) fn snappy_ease(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let start = critically_damped_step(t * CONTROL_SETTLE_SECS, SNAPPY_OMEGA);
    let end = critically_damped_step(CONTROL_SETTLE_SECS, SNAPPY_OMEGA);
    (start / end).clamp(0.0, 1.0)
}

fn request_frame(ctx: &egui::Context) {
    if !REPAINT_REQUESTED.replace(true) {
        ctx.request_repaint();
    }
}

/// Swapping between forward and inverse easing curves jumps when a pointer
/// changes direction. Keep the actual position and speed of each control.
pub(super) fn control(ctx: &egui::Context, id: egui::Id, active: bool) -> f32 {
    value(ctx, id, f32::from(active))
}

pub(super) fn value(ctx: &egui::Context, id: egui::Id, target: f32) -> f32 {
    let time = FRAME_TIME.get();
    let (value, moving) = ctx.data_mut(|data| {
        let spring = data.get_temp_mut_or_insert_with(id, || Slide::with_omega(target, SNAPPY_OMEGA));
        spring.advance(time, target);
        (spring.pos, spring.last_time.is_some())
    });
    if moving {
        request_frame(ctx);
    }
    value.clamp(0.0, 1.0)
}

#[derive(Default)]
pub(super) struct Transition {
    started: Option<f64>,
}

impl Transition {
    pub fn start(&mut self, time: f64) {
        self.started = Some(time);
    }

    pub fn progress(&self, ctx: &egui::Context, time: f64) -> f32 {
        let Some(start) = self.started else {
            return 1.0;
        };
        if !animations_enabled() {
            return 1.0;
        }
        let elapsed = (time - start).max(0.0);
        if elapsed >= TRANSITION_SETTLE_SECS {
            return 1.0;
        }
        let t = elapsed as f32;
        let val = critically_damped_step(t, SMOOTH_OMEGA);
        let vel = SMOOTH_OMEGA * SMOOTH_OMEGA * t * (-SMOOTH_OMEGA * t).exp();
        if (1.0 - val) < SPRING_EPS_POS && vel.abs() < SPRING_EPS_VEL {
            return 1.0;
        }
        request_frame(ctx);
        val
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct CategoryFrame {
    pub highlight: [f32; 9],
    pub zoom: [f32; 9],
    pub fill: [f32; 9],
    pub pinned: [f32; 9],
}

#[derive(Default)]
pub(super) struct Categories {
    transition: Transition,
    from: CategoryFrame,
    to: CategoryFrame,
}

impl Categories {
    pub fn sample(&self, ctx: &egui::Context, time: f64) -> CategoryFrame {
        let t = self.transition.progress(ctx, time);
        let blend = |a: [f32; 9], b: [f32; 9]| std::array::from_fn(|i| egui::lerp(a[i]..=b[i], t));
        CategoryFrame {
            highlight: blend(self.from.highlight, self.to.highlight),
            zoom: blend(self.from.zoom, self.to.zoom),
            fill: blend(self.from.fill, self.to.fill),
            pinned: blend(self.from.pinned, self.to.pinned),
        }
    }

    pub fn retarget(
        &mut self,
        time: f64,
        current: CategoryFrame,
        hovered: Option<Category>,
        pinned: Option<Category>,
    ) -> bool {
        let mut next = CategoryFrame::default();
        if let Some(cat) = hovered.or(pinned) {
            next.highlight[cat.index()] = 1.0;
        }
        if let Some(cat) = hovered {
            next.zoom[cat.index()] = 1.0;
        }
        if let Some(cat) = pinned.or(hovered) {
            next.fill[cat.index()] = 1.0;
        }
        if let Some(cat) = pinned {
            next.pinned[cat.index()] = 1.0;
        }
        if self.to == next {
            return false;
        }
        // Retarget from the currently drawn frame, even mid-transition.
        self.from = current;
        self.to = next;
        self.transition.start(time);
        true
    }
}

/// Two independently keyed surfaces ride opposite sides of one spring.
/// Reversing an in-flight change preserves both the visible ink and velocity.
pub(super) struct Blend<T> {
    sides: [T; 2],
    spring: Slide,
}

impl<T: Clone + PartialEq> Blend<T> {
    pub fn new(initial: T) -> Self {
        Self { sides: [initial.clone(), initial], spring: Slide::snappy(0) }
    }

    pub fn layers(&mut self, ctx: &egui::Context, time: f64, target: T) -> [(&T, f32); 2] {
        let existing = self.sides.iter().position(|side| *side == target);
        let index = existing.unwrap_or_else(|| {
            // A third destination replaces the less visible side.
            let index = usize::from(self.spring.pos < 0.5);
            self.sides[index] = target;
            index
        });
        let t = self.spring.position(ctx, time, index).clamp(0.0, 1.0);
        [(&self.sides[0], 1.0 - t), (&self.sides[1], t)]
    }

    pub fn frame(&mut self, ctx: &egui::Context, time: f64, target: T) -> [(T, f32); 2]
    where
        T: Copy,
    {
        self.layers(ctx, time, target).map(|(side, amount)| (*side, amount))
    }
}

// Velocity-preserving critically damped spring for continuous spatial slides.
#[derive(Clone)]
pub(super) struct Slide {
    omega: f32,
    pos: f32,
    vel: f32,
    target: f32,
    last_time: Option<f64>,
}

impl Slide {
    pub fn new(index: usize) -> Self {
        Self::with_omega(index as f32, SMOOTH_OMEGA)
    }

    pub fn snappy(index: usize) -> Self {
        Self::with_omega(index as f32, SNAPPY_OMEGA)
    }

    fn with_omega(pos: f32, omega: f32) -> Self {
        Self {
            omega,
            pos,
            vel: 0.0,
            target: pos,
            last_time: None,
        }
    }

    fn advance(&mut self, time: f64, target: f32) {
        if self.last_time.is_none() && self.target == target {
            return;
        }
        if !animations_enabled() {
            self.target = target;
            self.pos = target;
            self.vel = 0.0;
            self.last_time = None;
            return;
        }
        if let Some(previous) = self.last_time {
            // Integrate the old target up to this frame before redirecting.
            let dt = ((time - previous) as f32).clamp(0.0, 0.05);
            if dt > 0.0 {
                let displacement = self.pos - self.target;
                let decay = (-self.omega * dt).exp();
                let slope = self.vel + self.omega * displacement;
                let offset = displacement + slope * dt;
                self.pos = self.target + offset * decay;
                self.vel = (slope - self.omega * offset) * decay;
            }
        }
        self.target = target;
        if (target - self.pos).abs() < SPRING_EPS_POS && self.vel.abs() < SPRING_EPS_VEL {
            self.pos = target;
            self.vel = 0.0;
            self.last_time = None;
        } else {
            self.last_time = Some(time);
        }
    }

    pub fn sample(&mut self, ctx: &egui::Context, time: f64) -> f32 {
        self.towards(ctx, time, self.target)
    }

    pub fn returning(&self) -> bool {
        self.target == 0.0
    }

    pub fn position(&mut self, ctx: &egui::Context, time: f64, index: usize) -> f32 {
        self.towards(ctx, time, index as f32)
    }

    fn towards(&mut self, ctx: &egui::Context, time: f64, target: f32) -> f32 {
        self.advance(time, target);
        if self.last_time.is_some() {
            request_frame(ctx);
        }
        self.pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critically_damped_step_is_monotonic_and_bounded() {
        let mut prev = 0.0;
        for step in 0..=40 {
            let v = critically_damped_step(step as f32 * 0.015, SNAPPY_OMEGA);
            assert!(v >= prev && v <= 1.0);
            prev = v;
        }
        assert!(prev > 0.99);
        assert_eq!(snappy_ease(0.0), 0.0);
        assert_eq!(snappy_ease(1.0), 1.0);
    }
}
