use super::{clean_button, motion, sub_bold_font};
use crate::model::{format_count, format_gb};
use eframe::egui::{self, pos2, vec2, Color32, Id, Rect, Sense, Stroke, Ui};

pub(super) enum Choice {
    Cancel,
    Confirm,
}

#[derive(Clone, Copy)]
pub(super) struct Phase {
    pub amount: f32,
    pub interactive: bool,
}

/// Keep the same content, geometry and input barrier until the surface has
/// finished closing. A fast worker can finish while its review is still visible.
pub(super) struct Sheet<T> {
    content: Option<T>,
    closing: bool,
    spring: motion::Slide,
}

impl<T> Default for Sheet<T> {
    fn default() -> Self {
        Self {
            content: None,
            closing: false,
            spring: motion::Slide::snappy(0),
        }
    }
}

impl<T> Sheet<T> {
    pub(super) fn present(&mut self, content: T) {
        if self.content.is_none() {
            self.content = Some(content);
            self.closing = false;
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.content.is_some()
    }

    pub(super) fn dismiss(&mut self) {
        self.closing = true;
    }

    pub(super) fn show<R>(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        draw: impl FnOnce(&mut Ui, &mut T, Phase) -> Option<Choice>,
        accept: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        let content = self.content.as_mut()?;
        let time = ctx.input(|i| i.time);
        let t = self.spring.position(ctx, time, usize::from(!self.closing));
        if self.closing && t == 0.0 {
            self.content = None;
            ctx.request_repaint();
            return None;
        }

        // The seam settles before the ink. Keep the outer size constant so
        // egui's centering pass never shifts the hit targets between frames.
        let inset = (5.0 * (1.0 - t)).round() as i8;
        let frame = egui::Frame::new()
            .fill(Color32::from_rgb(29, 29, 32).gamma_multiply(t))
            .stroke(Stroke::new(1.0_f32, Color32::from_gray(65).gamma_multiply(t)))
            .corner_radius(18)
            .inner_margin(egui::Margin::symmetric(22, 22 - inset))
            .outer_margin(egui::Margin::symmetric(0, inset));
        let phase = Phase {
            amount: t,
            interactive: !self.closing && t >= 0.92,
        };
        let modal = egui::Modal::new(id)
            .area(egui::Modal::default_area(id).fade_in(false))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha((184.0 * t) as u8))
            .show(ctx, |ui| {
                // Disabling the whole Ui would tint every shape gray on the
                // first exit frame. Gate input separately from its appearance.
                ui.multiply_opacity(t * t);
                draw(ui, content, phase)
            });
        if self.closing {
            return None;
        }
        let choice = if modal.should_close() {
            Choice::Cancel
        } else if phase.interactive {
            modal.inner?
        } else {
            return None;
        };
        self.closing = true;
        ctx.request_repaint();
        matches!(choice, Choice::Confirm).then(|| accept(content))
    }
}

/// Keep recoverable files out of the free-space estimate. Each sheet owns
/// its totals so reopening a review cannot show a previous selection.
#[derive(Default)]
pub(super) struct Total {
    transition: Option<motion::Blend<(usize, u64, u64)>>,
}

impl Total {
    pub(super) fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        time: f64,
        count: usize,
        permanent: u64,
        recycled: u64,
    ) {
        let next = (count, permanent, recycled);
        let transition = self
            .transition
            .get_or_insert_with(|| motion::Blend::new(next));
        for (values, amount) in transition.frame(ui.ctx(), time, next) {
            if amount <= 0.0 {
                continue;
            }
            let (selected, freed, moved) = values;
            let offset = if values == next {
                1.0 - amount
            } else {
                amount - 1.0
            };
            let origin = rect.left_bottom() + vec2(0.0, -16.0 + offset * 3.0);
            let ink = Color32::from_gray(205).gamma_multiply(amount * amount);
            let line = |y: f32, label: String| {
                ui.painter().text(
                    origin + vec2(0.0, y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    sub_bold_font(12.5),
                    ink,
                );
            };
            let split = if freed > 0 && moved > 0 { 8.0 } else { 0.0 };
            if freed > 0 {
                line(-split, format!("Free up to {}", format_gb(freed)));
            }
            if moved > 0 {
                line(split, format!("{} to Trash", format_gb(moved)));
            }
            if freed == 0 && moved == 0 {
                line(0.0, format!("{} selected", format_count(selected as u64)));
            }
        }
    }
}

/// Place Cancel first in keyboard order. Changing the proposed action creates
/// a separate hit target so a held pointer cannot authorize a different action.
pub(super) fn actions(
    ui: &Ui,
    rect: Rect,
    label: &str,
    enabled: bool,
    interactive: bool,
) -> Option<Choice> {
    let confirm = clean_button::Action::Ready {
        label: label.into(),
        deep: true,
    };
    let cancel = clean_button::Action::Ready {
        label: "Cancel".into(),
        deep: false,
    };
    let right = rect.right();
    let cancel_right = right - confirm.width(ui) - 10.0;
    let mut clicked = None;
    for (action, edge, allowed, choice) in [
        (cancel, cancel_right, true, Choice::Cancel),
        (confirm, right, enabled, Choice::Confirm),
    ] {
        let width = action.width(ui);
        let bounds =
            Rect::from_min_size(pos2(edge - width, rect.bottom() - 32.0), vec2(width, 32.0));
        let id = ui.id().with(("sheet_action", action.label()));
        let can_click = allowed && interactive;
        let sense = if can_click {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(bounds, id, sense);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, can_click, action.label())
        });
        let focused = can_click && response.has_focus();
        let hover = motion::control(
            ui.ctx(),
            id.with("hover"),
            can_click && (response.hovered() || focused),
        );
        let press = motion::control(
            ui.ctx(),
            id.with("press"),
            can_click && response.is_pointer_button_down_on(),
        );
        let active = motion::control(ui.ctx(), id.with("allowed"), allowed);
        action.paint(
            ui,
            id,
            bounds,
            clean_button::Motion {
                alpha: 0.4 + 0.6 * active,
                press,
                hover,
                focused,
            },
        );
        if can_click
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            clicked = Some(choice);
        }
    }
    clicked
}
