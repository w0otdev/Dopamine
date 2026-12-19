use super::{clean_button, fit_text_with_ellipsis, sub_bold_font, ClearScope, DopamineApp, PAD_X};
use crate::icons::{draw_category_icon, draw_spinner};
use crate::model::{format_count, format_gb, Category};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense};

const MUTED: Color32 = Color32::from_rgba_premultiplied(141, 141, 147, 153); // secondaryLabel
const NORMAL: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF7);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Icon {
    None,
    Spinner,
    Category(Category),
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
    ) -> bool {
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
            return false;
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
            let enabled = !leaving && alpha >= 0.5 && !cleaning;
            let id = if cleaning {
                ui.id().with("footer_cleaning")
            } else {
                ui.id().with("footer_action")
            };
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
            (bounds.left() - 16.0, clicked)
        } else {
            (right, false)
        };

        // Pressing the message keeps the card's existing deselect/drag behavior.
        let message_y = center_y - 10.0;
        let message_rect =
            Rect::from_min_max(pos2(left, message_y - 10.0), pos2(text_end, message_y + 10.0));
        let message_down = !leaving
            && ui.input(|i| {
                i.pointer.primary_down()
                    && i.pointer
                        .press_origin()
                        .is_some_and(|pos| message_rect.contains(pos))
            });
        let message_press = ui
            .ctx()
            .animate_bool_with_time(ui.id().with("footer_message_press"), message_down, 0.09)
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
        let font = sub_bold_font(12.4);
        let text = fit_text_with_ellipsis(ui, &row.message, font.clone(), text_end - text_x);
        painter.text(
            pos2(text_x, y),
            Align2::LEFT_CENTER,
            text,
            font,
            row.color
                .gamma_multiply(alpha * (1.0 - 0.13 * message_press)),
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
        if let Some((scope, _)) = self.clear_armed {
            return Row {
                icon: scope.map_or(Icon::None, Icon::Category),
                message: "Caches and build folders are deleted for good. Click Confirm.".into(),
                color: Color32::from_rgb(0xFF, 0x9F, 0x0A), // systemOrange
                button: Some(clean_button::Action::Ready {
                    label: "Confirm".into(),
                    deep: self.deep_mode,
                }),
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
                Category::Trash => "The Trash is already empty.".into(),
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

        let (total_clearable, cat_count, reg_count) = self.clearable_all_summary();
        let has_dism = self.deep_mode
            && self.snapshot.has_dism_cleanup
            && !self.cleared_cats_this_scan[Category::Installers.index()];
        if (total_clearable == 0 || cat_count == 0) && reg_count == 0 && !has_dism {
            return Row {
                icon: Icon::None,
                message: "Nothing else is worth clearing right now.".into(),
                color: MUTED,
                button: None,
            };
        }

        let (msg, btn_label) = if self.deep_mode {
            let label = if self.scope_needs_admin(ClearScope::All) {
                "Deep clean (Admin)"
            } else {
                "Deep clean"
            };
            let text = match (total_clearable > 0, reg_count > 0, has_dism) {
                (true, true, true) => format!(
                    "Deep: {}, {} registry & WinSxS ready. Logins safe.",
                    format_gb(total_clearable),
                    format_count(reg_count)
                ),
                (true, true, false) => format!(
                    "Deep: {} & {} registry entries ready. Logins safe.",
                    format_gb(total_clearable),
                    format_count(reg_count)
                ),
                (true, false, true) => format!(
                    "Deep: {} & WinSxS component store ready. Logins safe.",
                    format_gb(total_clearable)
                ),
                (false, true, true) => format!(
                    "Deep: {} registry & WinSxS component store ready.",
                    format_count(reg_count)
                ),
                (false, false, true) => {
                    "Deep: WinSxS component store can be cleaned safely.".to_string()
                }
                _ => format!(
                    "Deep: {} across {} categories ready. Logins safe.",
                    format_gb(total_clearable),
                    cat_count
                ),
            };
            (text, label)
        } else if total_clearable > 0 && reg_count > 0 {
            (
                format!(
                    "{} & {} registry entries can be cleared. Logins stay safe.",
                    format_gb(total_clearable),
                    format_count(reg_count)
                ),
                "Clear all",
            )
        } else if total_clearable == 0 && reg_count > 0 {
            (
                format!(
                    "{} abandoned registry entries can be cleared safely.",
                    format_count(reg_count)
                ),
                "Clean registry",
            )
        } else if cat_count == 1 {
            (
                format!(
                    "{} can be cleared safely. Logins stay untouched.",
                    format_gb(total_clearable)
                ),
                "Clear all",
            )
        } else {
            (
                format!(
                    "{} across {} categories can be cleared. Logins stay safe.",
                    format_gb(total_clearable),
                    cat_count
                ),
                "Clear all",
            )
        };
        Row {
            icon: Icon::None,
            message: msg,
            color: NORMAL,
            button: Some(clean_button::Action::Ready {
                label: btn_label.to_string(),
                deep: self.deep_mode,
            }),
        }
    }
}
