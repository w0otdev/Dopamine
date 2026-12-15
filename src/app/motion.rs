use crate::model::Category;
use eframe::egui;

// All parts of a switch sample the same frame timestamp, including after a stall.
const DURATION: f64 = 0.22;

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn control(ctx: &egui::Context, id: egui::Id, active: bool) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, active, DURATION as f32, ease)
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
        let t = ((time - start) / DURATION).clamp(0.0, 1.0) as f32;
        if t < 1.0 {
            ctx.request_repaint();
        }
        ease(t)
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

pub(super) struct Slide {
    transition: Transition,
    from: f32,
    to: f32,
}

impl Slide {
    pub fn new(index: usize) -> Self {
        Self {
            transition: Transition::default(),
            from: index as f32,
            to: index as f32,
        }
    }

    pub fn sample(&self, ctx: &egui::Context, time: f64) -> f32 {
        let t = self.transition.progress(ctx, time);
        egui::lerp(self.from..=self.to, t)
    }

    pub fn returning(&self) -> bool {
        self.to == 0.0
    }

    pub fn position(&mut self, ctx: &egui::Context, time: f64, index: usize) -> f32 {
        let position = self.sample(ctx, time);
        if self.to != index as f32 {
            self.from = position;
            self.to = index as f32;
            self.transition.start(time);
            ctx.request_repaint();
        }
        position
    }
}
