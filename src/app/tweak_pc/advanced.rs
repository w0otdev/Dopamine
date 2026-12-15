use super::{
    back_button, bold_font, button, fit_text_with_ellipsis, last_toolbar_action, primary_button,
    refresh_button, reg_font, sub_bold_font, AMBER, BLUE, GREEN, MUTED, PAD_X, WHITE,
};
use crate::tweaks::advanced::{plans, Plan, Profile, Row, Source, Values};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};
use std::io;

pub(super) struct Editor {
    plans: Vec<Plan>,
    selected: usize,
    source: Source,
    profile: Profile,
    tab: usize,
    notice: Option<(String, Color32)>,
}

impl Editor {
    pub(super) fn new() -> io::Result<Self> {
        let plans = plans()?;
        let source = Source::PluggedIn;
        let profile = Profile::load(&plans[0], source);
        Ok(Self {
            plans,
            selected: 0,
            source,
            profile,
            tab: 0,
            notice: None,
        })
    }

    fn select(&mut self, selected: usize, source: Source) {
        self.selected = selected;
        self.source = source;
        self.profile = Profile::load(&self.plans[selected], source);
        self.notice = None;
    }

    fn refresh(&mut self) {
        let id = self.plans[self.selected].id;
        match plans() {
            Ok(plans) => {
                let selected = plans.iter().position(|plan| plan.id == id).unwrap_or(0);
                self.plans = plans;
                self.select(selected, self.source);
            }
            Err(error) => self.notice = Some((error.to_string(), AMBER)),
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, card: Rect, footer: Rect) -> bool {
        let left = card.left() + PAD_X;
        let right = card.right() - PAD_X;
        let top = card.top();
        let dirty = self.profile.values().any(Values::changed);
        let back = last_toolbar_action(card, 96.0);
        let back_clicked = back_button(ui, back, "Power", true);
        ui.painter().text(
            card.min + vec2(PAD_X, 20.0),
            Align2::LEFT_TOP,
            "Power editor",
            bold_font(24.0),
            WHITE,
        );
        let refresh = Rect::from_min_size(back.left_top() - vec2(92., 0.), vec2(82., 28.));
        let reload = if dirty {
            button(ui, refresh, "Discard", true, false).clicked()
        } else {
            refresh_button(ui, refresh)
        };
        if reload {
            self.refresh();
            ui.ctx().request_repaint();
        }
        let plan = Rect::from_min_size(refresh.left_top() - vec2(238.0, 0.0), vec2(226.0, 28.0));
        self.plan_picker(ui, plan, dirty);

        let mut x = left;
        let y = top + 79.0;
        for (index, group) in self.profile.groups.iter().enumerate() {
            let width = [107.0, 136.0, 91.0][index];
            let tab = Rect::from_min_size(pos2(x, y - 14.0), vec2(width, 28.0));
            if button(ui, tab, group.label, true, self.tab == index).clicked() {
                self.tab = index;
                ui.ctx().request_repaint();
            }
            if group.changed() {
                ui.painter()
                    .circle_filled(pos2(tab.right() - 9.0, y), 2.5, BLUE);
            }
            x += width + 6.0;
        }
        for (source, label, width, end) in [
            (Source::PluggedIn, "Plugged in", 98.0, right - 86.0),
            (Source::Battery, "Battery", 80.0, right),
        ] {
            let bounds = Rect::from_min_size(pos2(end - width, y - 14.0), vec2(width, 28.0));
            let active = source == self.source;
            let response = button(ui, bounds, label, !dirty || active, active);
            if dirty && !active {
                response.on_hover_text("Apply or discard changes before switching power source.");
            } else if !active && response.clicked() {
                self.select(self.selected, source);
                ui.ctx().request_repaint();
            }
        }

        for (index, row) in self.profile.groups[self.tab].rows.iter_mut().enumerate() {
            let y = top + 107.0 + index as f32 * 69.0;
            let bounds = Rect::from_min_size(pos2(left, y), vec2(right - left, 65.0));
            if edit_row(ui, bounds, row) {
                self.notice = None;
                ui.ctx().request_repaint();
            }
        }
        self.footer(ui, footer);
        back_clicked
    }

    fn plan_picker(&mut self, ui: &mut Ui, rect: Rect, dirty: bool) {
        let mut picker = control_ui(ui, "plan", rect);
        if dirty {
            picker.disable();
        }
        let mut selected = self.selected;
        let label = |plan: &Plan| {
            if plan.active {
                format!("{}  ·  Active", plan.name)
            } else {
                plan.name.clone()
            }
        };
        let response = egui::ComboBox::from_id_salt("plans")
            .selected_text(label(&self.plans[selected]))
            .width(rect.width())
            .truncate()
            .show_ui(&mut picker, |ui| {
                for (index, plan) in self.plans.iter().enumerate() {
                    ui.selectable_value(&mut selected, index, label(plan))
                        .on_hover_text(format!("{:032x}", plan.id));
                }
            })
            .response;
        response
            .on_hover_text("Choose the power plan to edit.")
            .on_disabled_hover_text("Apply or discard changes before switching plans.");
        if selected != self.selected {
            self.select(selected, self.source);
            ui.ctx().request_repaint();
        }
    }

    fn footer(&mut self, ui: &Ui, rect: Rect) {
        let left = rect.left() + PAD_X;
        let y = rect.center().y;
        let count = self.profile.values().filter(|v| v.changed()).count();
        let can_restore = self.profile.values().any(|v| v.original != v.current)
            && self.profile.values().any(|v| v.original != v.draft);
        let error = self
            .profile
            .groups
            .iter()
            .find_map(|group| group.validate().err());
        let label = if count > 0 {
            format!("Apply ({count})")
        } else {
            "Apply".to_owned()
        };
        let apply = primary_button(ui, rect, label, count > 0 && error.is_none());
        let restore = Rect::from_center_size(pos2(apply.rect.left() - 59.0, y), vec2(96.0, 32.0));
        if button(ui, restore, "Restore all", can_restore, false)
            .on_hover_text(
                "Stage original values across all three tabs for this plan and power source.",
            )
            .clicked()
        {
            self.profile.restore();
            self.notice = None;
            ui.ctx().request_repaint();
        }
        if apply.clicked() {
            let result = self.profile.apply();
            self.refresh();
            if let Err(err) = result {
                self.notice = Some((err.to_string(), AMBER));
            } else if self.notice.is_none() {
                let text = if self.plans[self.selected].active {
                    "Changes saved to the active plan."
                } else {
                    "Changes saved. They take effect when this plan is active."
                };
                self.notice = Some((text.to_owned(), GREEN));
            }
            ui.ctx().request_repaint();
        }

        let source = match self.source {
            Source::PluggedIn => "Plugged in",
            Source::Battery => "Battery",
        };
        let context = format!("{}  ·  {source}", self.plans[self.selected].name);
        let (message, color) = if let Some((text, color)) = &self.notice {
            (text.clone(), *color)
        } else if let Some(error) = error {
            (error.to_string(), AMBER)
        } else if count > 0 {
            (
                "Apply saves pending changes across all three tabs.".into(),
                BLUE,
            )
        } else if !self.plans[self.selected].active {
            (
                "This plan takes effect when you activate it in Windows.".into(),
                MUTED,
            )
        } else {
            (
                "Higher performance can increase heat and power use.".into(),
                MUTED,
            )
        };
        let width = restore.left() - left - 12.0;
        for (line, text, color, font) in [
            (y - 9.0, context.as_str(), WHITE, sub_bold_font(12.5)),
            (y + 9.0, message.as_str(), color, reg_font(12.0)),
        ] {
            let clipped = fit_text_with_ellipsis(ui, text, font.clone(), width);
            let bounds =
                ui.painter()
                    .text(pos2(left, line), Align2::LEFT_CENTER, &clipped, font, color);
            if clipped != text {
                ui.interact(
                    bounds,
                    ui.id().with(("power_notice", line.to_bits())),
                    Sense::hover(),
                )
                .on_hover_text(text);
            }
        }
    }
}

fn control_ui(ui: &mut Ui, label: &str, rect: Rect) -> Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("power_control", label))
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = rect.height();
    child.spacing_mut().slider_width = rect.width() - 58.0;
    child.visuals_mut().selection.bg_fill = Color32::from_rgb(49, 105, 161);
    child
}

fn edit_row(ui: &mut Ui, rect: Rect, row: &mut Row) -> bool {
    let setting = row.setting;
    let y = rect.center().y;
    let x = rect.left();
    let control = Rect::from_min_size(pos2(rect.right() - 292.0, y - 14.0), vec2(204.0, 28.0));
    let width = control.left() - x - 10.0;
    let painter = ui.painter();
    painter.hline(
        rect.left()..=rect.right(),
        rect.bottom(),
        egui::Stroke::new(1.0_f32, Color32::from_white_alpha(12)),
    );
    painter.text(
        pos2(x, y - 17.0),
        Align2::LEFT_CENTER,
        setting.label,
        bold_font(13.0),
        WHITE,
    );
    let detail = fit_text_with_ellipsis(ui, setting.detail, reg_font(11.8), width);
    let bounds = painter.text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        &detail,
        reg_font(11.8),
        MUTED,
    );
    if detail != setting.detail {
        ui.interact(
            bounds,
            ui.id().with(("detail", setting.label)),
            Sense::hover(),
        )
        .on_hover_text(setting.detail);
    }
    let values = match &mut row.values {
        Ok(values) => values,
        Err(error) => {
            let bounds = painter.text(
                pos2(x, y + 17.0),
                Align2::LEFT_CENTER,
                "Unavailable on this plan",
                sub_bold_font(11.5),
                AMBER,
            );
            ui.interact(
                bounds,
                ui.id().with(("power_error", setting.label)),
                Sense::hover(),
            )
            .on_hover_text(error.as_str());
            return false;
        }
    };
    let mut status = format!("Current  {}", setting.display(values.current));
    let mut color = MUTED;
    if values.original != values.current {
        status.push_str(&format!(
            "    Original  {}",
            setting.display(values.original)
        ));
        color = GREEN;
    }
    if values.changed() {
        color = BLUE;
        painter.rect_filled(
            Rect::from_min_size(pos2(rect.left() - 8., y - 19.0), vec2(3.0, 38.0)),
            2,
            BLUE,
        );
    }
    let clipped = fit_text_with_ellipsis(ui, &status, sub_bold_font(11.5), width);
    let bounds = painter.text(
        pos2(x, y + 17.0),
        Align2::LEFT_CENTER,
        &clipped,
        sub_bold_font(11.5),
        color,
    );
    if status != clipped {
        ui.interact(
            bounds,
            ui.id().with(("power_value", setting.label)),
            Sense::hover(),
        )
        .on_hover_text(status);
    }

    let previous = values.draft;
    let mut child = control_ui(ui, setting.label, control);
    if setting.choices.is_empty() {
        child.add(
            egui::Slider::new(&mut values.draft, 0..=100)
                .suffix("%")
                .trailing_fill(true),
        );
    } else {
        egui::ComboBox::from_id_salt(setting.label)
            .selected_text(setting.display(values.draft))
            .width(control.width())
            .truncate()
            .show_ui(&mut child, |ui| {
                for (index, label) in setting.choices.iter().enumerate() {
                    ui.selectable_value(&mut values.draft, index as u32, *label);
                }
            })
            .response
            .on_hover_text(setting.display(values.draft));
    }
    let reset = Rect::from_center_size(pos2(rect.right() - 44.0, y), vec2(66.0, 26.0));
    if values.changed() {
        if button(ui, reset, "Revert", true, false).clicked() {
            values.draft = values.current;
        }
    } else if values.current != values.original
        && button(ui, reset, "Restore", true, false).clicked()
    {
        values.draft = values.original;
    }
    previous != values.draft
}
