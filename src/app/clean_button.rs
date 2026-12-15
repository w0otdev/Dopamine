use super::bold_font;
use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Sense, Shape, Stroke};
use std::f32::consts::PI;

const AMBER: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x0A); // Apple Dark systemOrange
const SYSTEM_BLUE: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF);
const SECONDARY_LABEL: Color32 = Color32::from_rgba_premultiplied(141, 141, 147, 153);
const TERTIARY_FILL: Color32 = Color32::from_rgba_premultiplied(28, 28, 31, 61);

// 4-layer Apple Liquid Glass capsule pill: translucent base, rim stroke, and overhead specular arc.
pub(super) fn paint_glass_pill(
    painter: &Painter,
    rect: Rect,
    base: Color32,
    rim: Color32,
    specular_alpha: f32,
    alpha: f32,
) {
    let radius = (rect.height() * 0.5).round().max(1.0);
    let corner = CornerRadius::same(radius as u8);
    painter.rect_filled(rect, corner, base.gamma_multiply(alpha));
    if specular_alpha > 0.004 {
        let spec_col = Color32::WHITE.gamma_multiply(specular_alpha * alpha);
        if rect.width() > 2.0 * radius + 4.0 {
            painter.line_segment(
                [
                    pos2(rect.left() + radius, rect.top() + 1.0),
                    pos2(rect.right() - radius, rect.top() + 1.0),
                ],
                Stroke::new(1.0_f32, spec_col),
            );
        } else {
            let c = rect.center();
            let r = (radius - 1.0).max(1.0);
            let pts = [
                pos2(c.x - r * 0.65, c.y - r * 0.76),
                pos2(c.x, c.y - r),
                pos2(c.x + r * 0.65, c.y - r * 0.76),
            ];
            painter.add(Shape::line(pts.to_vec(), Stroke::new(1.0_f32, spec_col)));
        }
    }
    painter.rect_stroke(
        rect,
        corner,
        Stroke::new(1.0_f32, rim.gamma_multiply(alpha)),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn toggle(
    ui: &egui::Ui,
    rect: Rect,
    selected: bool,
    scanning: bool,
    enabled: bool,
) -> bool {
    let id = ui.id().with("deep_mode_btn");
    let resp = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, selected, "Deep scan")
    });
    let hot = enabled && (resp.hovered() || resp.has_focus());
    let clicked = enabled && resp.clicked();
    let down = enabled && resp.is_pointer_button_down_on();
    let hover = super::motion::control(ui.ctx(), id.with("hover"), hot);
    let active = super::motion::control(ui.ctx(), id.with("active"), selected != clicked);
    let painter = ui.painter();
    let alpha = if enabled { 1.0 } else { 0.45 };
    let base = TERTIARY_FILL
        .blend(Color32::from_white_alpha((18.0 * hover) as u8))
        .blend(AMBER.gamma_multiply(0.18 * active + 0.08 * active * hover));
    let rim = Color32::from_white_alpha((30.0 + 18.0 * hover) as u8)
        .blend(AMBER.gamma_multiply(0.42 * active));
    paint_glass_pill(painter, rect, base, rim, 0.18 + 0.06 * hover + 0.04 * active, alpha);
    if resp.has_focus() {
        let ring = if active > 0.5 { AMBER } else { SYSTEM_BLUE };
        painter.rect_stroke(
            rect,
            CornerRadius::same((rect.height() * 0.5).round() as u8),
            Stroke::new(1.5_f32, ring.gamma_multiply(0.88)),
            egui::StrokeKind::Inside,
        );
    }
    let color = SECONDARY_LABEL
        .lerp_to_gamma(Color32::WHITE, hover)
        .lerp_to_gamma(AMBER, active)
        .gamma_multiply(alpha);
    let center = rect.center() + vec2(0.0, if down { 1.0 } else { 0.0 });
    broom(
        ui,
        id,
        pos2(rect.left() + 21.0, center.y),
        hot || (scanning && selected),
        false,
        color,
        Color32::from_rgb(0x22, 0x22, 0x25),
    );
    painter.text(
        center + vec2(13.0, 0.0),
        egui::Align2::CENTER_CENTER,
        "Deep scan",
        bold_font(12.2),
        color,
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if selected {
                "Switch back to standard scanning"
            } else {
                "Include extra caches, registry entries and Windows cleanup options"
            });
    }
    clicked
}

#[derive(PartialEq, Eq, Hash)]
pub(super) enum Action {
    Ready { label: String, deep: bool },
    Cleaning,
}

pub(super) struct Motion {
    pub alpha: f32,
    pub press: f32,
    pub hover: f32,
    pub focused: bool,
}

impl Action {
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Ready { label, .. } => label,
            Self::Cleaning => "Cleaning",
        }
    }

    pub(super) fn width(&self, ui: &egui::Ui) -> f32 {
        let padding = match self {
            Self::Cleaning => 68.0,
            Self::Ready { deep: true, .. } => 54.0,
            Self::Ready { deep: false, .. } => 30.0,
        };
        let text = ui
            .fonts(|f| f.layout_no_wrap(self.label().to_owned(), bold_font(12.2), Color32::WHITE));
        text.size().x + padding
    }

    pub(super) fn paint(&self, ui: &egui::Ui, id: egui::Id, bounds: Rect, motion: Motion) {
        let Motion {
            alpha,
            press,
            hover,
            focused,
        } = motion;
        let painter = ui.painter();
        // Animate only the drawing. The hit area stays at the resting size.
        let scale = 1.0 - 0.04 * press - 0.06 * (1.0 - alpha);
        let center = bounds.center() + vec2(0.0, 1.0 * press);
        let rect = Rect::from_center_size(center, bounds.size() * scale);
        let radius = (rect.height() * 0.5).round() as u8;
        let font = bold_font(12.2 * scale);
        if matches!(self, Self::Ready { deep: false, .. }) {
            let fill = Color32::from_rgb(0x2C, 0x2C, 0x2E)
                .blend(Color32::from_white_alpha((26.0 * hover) as u8))
                .blend(Color32::from_black_alpha((32.0 * press) as u8));
            let rim = Color32::from_white_alpha((44.0 + 28.0 * hover) as u8);
            paint_glass_pill(painter, rect, fill, rim, 0.28 * (1.0 - press), alpha);
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                self.label(),
                font,
                Color32::WHITE.gamma_multiply(alpha),
            );
        } else {
            let cleaning = matches!(self, Self::Cleaning);
            let ink = Color32::from_rgb(0x0A, 0x0D, 0x11).gamma_multiply(alpha);
            let fill = AMBER
                .blend(Color32::from_white_alpha((48.0 * hover) as u8))
                .blend(Color32::from_black_alpha((36.0 * press) as u8));
            let rim = Color32::from_white_alpha((66.0 + 26.0 * hover) as u8);
            paint_glass_pill(painter, rect, fill, rim, 0.36 * (1.0 - press), alpha);
            let inset = if cleaning { 31.0 } else { 23.0 };
            broom(
                ui,
                id,
                pos2(rect.left() + inset * scale, center.y),
                cleaning || hover > 0.0,
                cleaning,
                ink,
                fill.gamma_multiply(alpha),
            );
            painter.text(
                rect.right_center() - vec2(15.0 * scale, 0.0),
                egui::Align2::RIGHT_CENTER,
                self.label(),
                font,
                ink,
            );
        }
        if focused {
            let ring = if matches!(self, Self::Ready { deep: false, .. }) {
                SYSTEM_BLUE
            } else {
                Color32::WHITE
            };
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius),
                Stroke::new(1.5_f32, ring.gamma_multiply(0.90 * alpha)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn broom(
    ui: &egui::Ui,
    id: egui::Id,
    center: Pos2,
    moving: bool,
    wide: bool,
    ink: Color32,
    fill: Color32,
) {
    let intensity = super::motion::control(ui.ctx(), id.with("motion"), moving);
    let phase = ui.input(|i| (i.time / 1.12).fract() as f32);
    if moving {
        ui.ctx().request_repaint();
    }
    let travel = if wide { 10.0 } else { 3.0 };
    sweep(ui.painter(), center, phase, intensity, travel, ink, fill);
}

// The bristles stay on the floor for the working stroke, then lift on the return.
fn sweep(
    painter: &Painter,
    center: Pos2,
    phase: f32,
    motion: f32,
    travel: f32,
    ink: Color32,
    fill: Color32,
) {
    let stroke = (phase / 0.43).min(1.0);
    let recovery = ((phase - 0.43) / 0.57).max(0.0);
    let offset = ((stroke * PI).cos() + 1.0 - (recovery * PI).cos()) * motion;
    let lift = (recovery * PI).sin() * motion;
    let tilt = 0.62 - 0.23 * offset + 0.11 * lift;
    let foot = center + vec2(-3.5 + travel * offset, 7.0 - 3.2 * lift);
    let neck = foot + vec2(tilt.sin() * 6.0, -5.6);
    let tip = neck + vec2(tilt.sin(), -tilt.cos()) * 10.0;
    painter.line_segment([neck, tip], Stroke::new(2.3_f32, ink));
    painter.circle_filled(tip, 1.15, ink);
    painter.add(Shape::convex_polygon(
        vec![
            neck + vec2(-2.8, -0.8),
            neck + vec2(2.6, 0.6),
            foot + vec2(5.3, 0.0),
            foot + vec2(-5.3, 0.0),
        ],
        ink,
        Stroke::NONE,
    ));
    for dx in [-1.8, 1.6] {
        let end = foot + vec2(dx, 0.0);
        painter.line_segment([end, end + vec2(1.3, -2.7)], Stroke::new(0.9_f32, fill));
    }

    if motion > 0.0 {
        // Dust breaks loose near the end of the stroke and disperses independently.
        for (delay, distance, height) in [(0.25, 6.0, 3.0), (0.32, 4.0, 6.0), (0.38, 8.0, 1.8)] {
            let t = ((phase - delay) / 0.44).clamp(0.0, 1.0);
            let opacity = (PI * t).sin().max(0.0) * motion;
            let pos = center + vec2(-7.0 - travel - distance * t, 6.0 - height * (PI * t).sin());
            painter.circle_filled(pos, 1.1, ink.gamma_multiply(opacity));
        }
        let shine = (((phase - 0.44) / 0.44).clamp(0.0, 1.0) * PI)
            .sin()
            .max(0.0)
            * motion;
        let sparkle = center + vec2(travel + 2.0, 3.0);
        for ray in [vec2(2.3, 0.0), vec2(0.0, 3.0)] {
            painter.line_segment(
                [sparkle - ray * shine, sparkle + ray * shine],
                Stroke::new(1.2_f32, ink.gamma_multiply(shine)),
            );
        }
    }
}
