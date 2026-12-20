use super::{motion, SYSTEM_GREEN};
use crate::{icons::draw_hammer_icon, release};
use eframe::egui::{self, vec2, Color32, Pos2, Rect, Sense, Ui};
use std::sync::{Arc, OnceLock};
use std::thread;

pub(super) struct Indicator {
    message: Arc<OnceLock<String>>,
    reveal: motion::Slide,
    phase: f32,
}

impl Indicator {
    pub(super) fn check(ctx: &egui::Context) -> Self {
        let message = Arc::new(OnceLock::new());
        let result = Arc::clone(&message);
        let ctx = ctx.clone();
        let _ = thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                if let Some(tag) = release::newer_tag() {
                    let label = format!("Dopamine {tag} available · Open release on GitHub");
                    let _ = result.set(label);
                    ctx.request_repaint();
                }
            });
        Self {
            message,
            reveal: motion::Slide::new(0),
            phase: 0.0,
        }
    }

    /// Return the space occupied at the end of the status line.
    pub(super) fn show(&mut self, ui: &Ui, end: Pos2, time: f64, active: bool) -> f32 {
        let Some(message) = self.message.get() else {
            return 0.0;
        };
        let ctx = ui.ctx();
        let t = self.reveal.position(ctx, time, 1);
        let width = 32.0 * t;
        // Let the path or Open Trash action slide clear before the ink appears.
        let alpha = egui::remap_clamp(t, 0.6..=1.0, 0.0..=1.0).powi(2);
        if alpha <= 0.0 {
            return width;
        }

        let center = end - vec2(9.0, 0.0);
        let bounds = Rect::from_center_size(center, vec2(28.0, 24.0));
        let id = ui.id().with("open_release");
        let active = active && !ui.memory(|m| m.any_popup_open());
        let enabled = active && t > 0.96;
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(bounds, id, sense);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, message.as_str())
        });
        let hover = motion::control(
            ctx,
            id.with("hover"),
            enabled && (response.hovered() || response.has_focus()),
        );
        let press = motion::control(
            ctx,
            id.with("press"),
            enabled && response.is_pointer_button_down_on(),
        );

        let light = breath(ctx, &mut self.phase, active);
        let center = center + vec2(0.0, press);
        let glow = Rect::from_center_size(center + vec2(1.5, -1.5), vec2(16.0, 16.0));
        let tint = SYSTEM_GREEN.gamma_multiply(alpha * (0.05 + 0.19 * light + 0.10 * hover));
        ui.painter()
            .add(egui::epaint::RectShape::filled(glow, 8.0, tint).with_blur_width(14.0));
        let ink = SYSTEM_GREEN
            .lerp_to_gamma(
                Color32::from_rgb(123, 255, 166),
                0.45 * light + 0.55 * hover,
            )
            .gamma_multiply(alpha * (0.74 + 0.26 * light) * (1.0 - 0.18 * press));
        draw_hammer_icon(ui.painter(), center, 14.5, ink);

        if enabled
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(message.as_str())
                .clicked()
        {
            ctx.open_url(egui::OpenUrl::new_tab(release::latest_url()));
        }
        width
    }
}

fn breath(ctx: &egui::Context, phase: &mut f32, active: bool) -> f32 {
    const INHALE: f32 = 1.2;
    const EXHALE: f32 = 2.0;
    const PERIOD: f32 = INHALE + EXHALE;

    if !motion::animations_enabled() {
        return 0.8;
    }
    let (playing, dt, predicted) = ctx.input(|i| {
        (
            active && i.focused && i.viewport().minimized != Some(true),
            i.unstable_dt,
            i.predicted_dt,
        )
    });
    if playing {
        *phase = (*phase + dt.clamp(0.0, 0.1)) % PERIOD;
    }
    let t = if *phase < INHALE {
        *phase / INHALE
    } else {
        (PERIOD - *phase) / EXHALE
    };
    if playing {
        // Spend fewer frames near the two quiet ends of the curve. egui
        // subtracts one predicted frame from scheduled repaint delays.
        let fps = egui::lerp(12.0..=30.0, 4.0 * t * (1.0 - t));
        ctx.request_repaint_after_secs(predicted + 1.0 / fps);
    }
    t * t * (3.0 - 2.0 * t)
}
