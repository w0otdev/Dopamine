use super::{clean_button, paint_line, sub_bold_font, ClearScope, DopamineApp, PAD_X};
use crate::icons::{draw_category_icon, draw_spinner};
use crate::model::{format_count, format_gb, Category, CleanGroup, CLEAR_CACHE_THRESHOLD};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense};

const MUTED: Color32 = Color32::from_rgba_premultiplied(141, 141, 147, 153); // secondaryLabel
const NORMAL: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF7);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Icon {
    None,
    Spinner,
    Category(Category),
}

pub(super) enum Command {
    Review,
    Quick,
}

pub(super) struct Row {
    icon: Icon,
    message: String,
    color: Color32,
    button: Option<clean_button::Action>,
}

impl Row {
    fn same_view(&self, next: &Self) -> bool {
        // Progress numbers and the current file category can change every frame.
        self.button == next.button
            && (self.icon == next.icon || self.button == Some(clean_button::Action::Cleaning))
    }
}

#[derive(Default)]
pub(super) struct Footer {
    target: Option<Row>,
    outgoing: Option<Row>,
    transition: super::motion::Transition,
    exit_alpha: f32,
    alpha: f32,
    press: f32,
}

impl Footer {
    pub(super) fn show(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        next: Row,
        dt: f32,
        time: f64,
        scan_angle: f32,
        active: bool,
    ) -> Option<Command> {
        let changed = self.target.as_ref().is_none_or(|row| !row.same_view(&next));
        if changed {
            // Only the row actually on screen can leave. A rapid switch replaces
            // the pending destination without ever enabling its old action.
            if self.alpha == 0.0 {
                self.outgoing = None;
            } else if self.outgoing.is_none() {
                self.outgoing = self.target.take();
            }
            self.exit_alpha = self.alpha;
            self.transition.start(time);
        }
        self.target = Some(next);
        let progress = self.transition.progress(ui.ctx(), time);
        if progress >= 0.5 && self.outgoing.is_some() {
            self.outgoing = None;
            self.press = 0.0;
        }
        let leaving = self.outgoing.is_some();
        let alpha = if leaving {
            self.exit_alpha * (1.0 - 2.0 * progress)
        } else if self.exit_alpha > 0.0 {
            (2.0 * progress - 1.0).max(0.0)
        } else {
            progress
        };
        self.alpha = alpha;
        let Some(row) = self.outgoing.as_ref().or(self.target.as_ref()) else {
            return None;
        };
        let offset = 7.0 * (1.0 - alpha);
        let center_y = rect.center().y;
        let left = rect.left() + PAD_X;
        let right = rect.right() - PAD_X;
        let (text_end, clicked) = if let Some(button) = &row.button {
            let width = button.width(ui);
            let bounds =
                Rect::from_min_size(pos2(right - width, center_y - 16.0), vec2(width, 32.0));
            let cleaning = *button == clean_button::Action::Cleaning;
            let enabled = active && !leaving && alpha >= 0.85 && !cleaning;
            let quick = *button == clean_button::Action::Quick;
            let id = ui.id().with(("footer_action", quick, cleaning, row.icon));
            let sense = if enabled {
                Sense::click()
            } else {
                Sense::hover()
            };
            let response = ui.interact(bounds, id, sense);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, button.label())
            });
            let focused = enabled && response.has_focus();
            let hot = enabled && (response.hovered() || focused);
            let clicked = enabled && response.clicked();
            let down = enabled && response.is_pointer_button_down_on();
            if enabled {
                response.on_hover_cursor(egui::CursorIcon::PointingHand);
            }

            // A fast click or keyboard activation still gets a full press frame.
            let target = if down { 1.0 } else { 0.0 };
            let step = dt / if down { 0.065 } else { 0.12 };
            if clicked {
                self.press = 1.0;
            } else {
                self.press += (target - self.press).clamp(-step, step);
            }
            if self.press != target || clicked {
                ui.ctx().request_repaint();
            }
            let motion = clean_button::Motion {
                alpha,
                press: self.press,
                hover: super::motion::control(ui.ctx(), id.with("hover"), hot),
                focused,
            };
            button.paint(ui, id, bounds.translate(vec2(0.0, offset)), motion);
            let mut end = bounds.left() - 16.0;
            let mut command = clicked.then_some(if quick { Command::Quick } else { Command::Review });
            if quick {
                let review = clean_button::Action::Ready {
                    label: "Review all".into(),
                    deep: false,
                };
                let width = review.width(ui);
                let rect = Rect::from_min_size(
                    pos2(bounds.left() - width - 10.0, bounds.top()),
                    vec2(width, bounds.height()),
                );
                let id = ui.id().with("review_all");
                let response = ui.interact(rect, id, sense);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, review.label())
                });
                let focused = enabled && response.has_focus();
                let hot = enabled && (response.hovered() || focused);
                let down = enabled && response.is_pointer_button_down_on();
                let motion = clean_button::Motion {
                    alpha,
                    press: super::motion::control(ui.ctx(), id.with("press"), down),
                    hover: super::motion::control(ui.ctx(), id.with("hover"), hot),
                    focused,
                };
                review.paint(ui, id, rect.translate(vec2(0.0, offset)), motion);
                if enabled && response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    command = Some(Command::Review);
                }
                end = rect.left() - 16.0;
            }
            (end, command)
        } else {
            (right, None)
        };

        // Pressing the message keeps the card's existing deselect/drag behavior.
        let message_y = center_y - 10.0;
        let message_rect =
            Rect::from_min_max(pos2(left, message_y - 10.0), pos2(text_end, message_y + 10.0));
        let message_down = active && !leaving
            && ui.input(|i| {
                i.pointer.primary_down()
                    && i.pointer
                        .press_origin()
                        .is_some_and(|pos| message_rect.contains(pos))
            });
        let message_press = super::motion::control(ui.ctx(), ui.id().with("footer_message_press"), message_down)
            .max(self.press);
        let y = message_y + offset + message_press;
        let painter = ui.painter();
        let mut text_x = left;
        let icon_center = pos2(left + 8.0, y);
        match row.icon {
            Icon::Spinner => {
                draw_spinner(
                    painter,
                    icon_center,
                    14.0,
                    scan_angle,
                    Color32::from_gray(157).gamma_multiply(alpha),
                );
                text_x += 24.0;
            }
            Icon::Category(cat) => {
                let size = 15.0 - message_press - 1.5 * (1.0 - alpha);
                let icon = Rect::from_center_size(icon_center, vec2(size, size));
                draw_category_icon(painter, icon, cat, alpha);
                text_x += 24.0;
            }
            Icon::None => {}
        }
        paint_line(
            painter,
            pos2(text_x, y),
            Align2::LEFT_CENTER,
            &row.message,
            sub_bold_font(12.4),
            row.color.gamma_multiply(alpha * (1.0 - 0.13 * message_press)),
            text_end - text_x,
        );
        clicked
    }
}

impl DopamineApp {
    pub(super) fn footer_row(&self, freed: f64) -> Row {
        if self.is_scanning {
            return Row {
                icon: Icon::Spinner,
                message: "Looking for things you can clear".into(),
                color: MUTED,
                button: None,
            };
        }
        if let Some(cat) = self.clearing_bar_cat() {
            let message = if freed >= 1.0 {
                format!("{}   ·   {} freed", cat.label(), format_gb(freed as u64))
            } else {
                format!("Cleaning {}", cat.label())
            };
            return Row {
                icon: Icon::Category(cat),
                message,
                color: NORMAL,
                button: Some(clean_button::Action::Cleaning),
            };
        }
        if let Some(cat) = self.pinned_cat {
            let icon = Icon::Category(cat);
            if self.is_cat_clearable(cat) {
                let (message, base_label) = self.category_clear_copy(cat);
                let label = if self.scope_needs_admin(ClearScope::Single(cat)) {
                    format!("{base_label} (Admin)")
                } else {
                    base_label.to_string()
                };
                return Row {
                    icon,
                    message,
                    color: NORMAL,
                    button: Some(clean_button::Action::Ready {
                        label,
                        deep: self.deep_mode,
                    }),
                };
            }
            let message = match cat {
                Category::SystemData => "System data is immutable and protected by Windows.".into(),
                Category::Apps => "Installed applications cannot be bulk cleared.".into(),
                Category::Trash if self.trash_protected => {
                    "Files just moved to Trash are protected until you rescan.".into()
                }
                Category::Trash if self.snapshot.categories[cat.index()].bytes > 0 => {
                    "The Recycle Bin has changed. Rescan to review it.".into()
                }
                Category::Trash => "The Recycle Bin is empty.".into(),
                _ => format!("Nothing to clear in {} right now.", cat.label()),
            };
            let color = if cat == Category::SystemData {
                Color32::from_rgb(0xFF, 0x45, 0x3A) // systemRed
            } else {
                MUTED
            };
            return Row {
                icon,
                message,
                color,
                button: None,
            };
        }

        let (total, categories, registry) = self.clearable_all_summary();
        if categories == 0 {
            return Row {
                icon: Icon::None,
                message: "Nothing else is worth clearing right now.".into(),
                color: MUTED,
                button: None,
            };
        }

        let quick = self.snapshot.browser_cache_bytes;
        if quick >= CLEAR_CACHE_THRESHOLD && self.is_cat_clearable(Category::SocialBrowser) {
            return Row {
                icon: Icon::Category(Category::SocialBrowser),
                message: format!(
                    "Quick clean removes {} of browser cache only.",
                    format_gb(quick)
                ),
                color: NORMAL,
                button: Some(clean_button::Action::Quick),
            };
        }

        let windows = self.snapshot.groups.contains_key(&CleanGroup::Windows);
        let mut parts = Vec::with_capacity(3);
        if total > 0 {
            parts.push(format_gb(total));
        }
        if registry > 0 {
            parts.push(format!("{} registry entries", format_count(registry)));
        }
        if windows {
            parts.push("Windows components".into());
        }
        let message = format!("{} to review", parts.join("  ·  "));
        let label = if self.deep_mode { "Review deep clean" } else { "Review all" };
        Row {
            icon: Icon::None,
            message,
            color: NORMAL,
            button: Some(clean_button::Action::Ready {
                label: label.into(),
                deep: self.deep_mode,
            }),
        }
    }
}
