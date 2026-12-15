use crate::model::Category;
use eframe::egui;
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

fn animations_enabled() -> bool {
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok == 0 || enabled != 0
}

// Analytical critically damped unit step: x(t) = 1 - (1 + omega * t) * exp(-omega * t).
fn critically_damped_step(elapsed: f32, omega: f32) -> f32 {
    if elapsed <= 0.0 {
        return 0.0;
    }
    let wt = omega * elapsed;
    (1.0 - (1.0 + wt) * (-wt).exp()).clamp(0.0, 1.0)
}

fn snappy_ease(t: f32) -> f32 {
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

pub(super) fn control(ctx: &egui::Context, id: egui::Id, active: bool) -> f32 {
    let duration = if animations_enabled() {
        CONTROL_SETTLE_SECS
    } else {
        0.0
    };
    ctx.animate_bool_with_time_and_easing(id, active, duration, snappy_ease)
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
        ctx.request_repaint();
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

// Velocity-preserving critically damped spring for continuous spatial slides.
pub(super) struct Slide {
    omega: f32,
    pos: f32,
    vel: f32,
    target: f32,
    last_time: Option<f64>,
}

impl Slide {
    pub fn new(index: usize) -> Self {
        Self::with_omega(index, SMOOTH_OMEGA)
    }

    pub fn snappy(index: usize) -> Self {
        Self::with_omega(index, SNAPPY_OMEGA)
    }

    fn with_omega(index: usize, omega: f32) -> Self {
        let pos = index as f32;
        Self {
            omega,
            pos,
            vel: 0.0,
            target: pos,
            last_time: None,
        }
    }

    pub fn sample(&mut self, ctx: &egui::Context, time: f64) -> f32 {
        if !animations_enabled() {
            self.pos = self.target;
            self.vel = 0.0;
            self.last_time = None;
            return self.pos;
        }
        if (self.target - self.pos).abs() < SPRING_EPS_POS && self.vel.abs() < SPRING_EPS_VEL {
            self.pos = self.target;
            self.vel = 0.0;
            self.last_time = None;
            return self.pos;
        }
        let dt = match self.last_time {
            Some(prev) => ((time - prev) as f32).clamp(0.0, 0.05),
            None => 0.0,
        };
        self.last_time = Some(time);
        if dt > 0.0 {
            // Exact analytical step for x'' + 2*omega*x' + omega^2*(x - target) = 0
            let disp = self.pos - self.target;
            let e = (-self.omega * dt).exp();
            let c = self.vel + self.omega * disp;
            self.pos = self.target + (disp + c * dt) * e;
            self.vel = (c - self.omega * (disp + c * dt)) * e;
        }
        if (self.target - self.pos).abs() < SPRING_EPS_POS && self.vel.abs() < SPRING_EPS_VEL {
            self.pos = self.target;
            self.vel = 0.0;
            self.last_time = None;
        } else {
            ctx.request_repaint();
        }
        self.pos
    }

    pub fn returning(&self) -> bool {
        self.target == 0.0
    }

    pub fn position(&mut self, ctx: &egui::Context, time: f64, index: usize) -> f32 {
        let next = index as f32;
        if self.target != next {
            self.sample(ctx, time);
            self.target = next;
            if !animations_enabled() {
                self.pos = next;
                self.vel = 0.0;
                self.last_time = None;
            } else {
                self.last_time = Some(time);
                ctx.request_repaint();
            }
        }
        self.sample(ctx, time)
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
