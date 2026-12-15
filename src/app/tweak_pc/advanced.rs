use super::{
    apply_glass_widget_visuals, back_button, bold_font, button, fit_text_with_ellipsis,
    grouped_platter_shape, last_toolbar_action, motion, muted_ink, paint_glass_capsule,
    primary_button, refresh_button, reg_font, separator_color, sub_bold_font,
    tertiary_label, AMBER, BLUE, GREEN, PAD_X, WHITE,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::tweaks::advanced::{plans, Plan, Profile, Row, Source, Values};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui};
use std::borrow::Cow;
use std::io;

pub(super) struct Editor {
    plans: Vec<Plan>,
    selected: usize,
    source: Source,
    profile: Profile,
    tab: usize,
    tab_slide: motion::Slide,
    source_slide: motion::Slide,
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
            tab_slide: motion::Slide::new(0),
            source_slide: motion::Slide::new(0),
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
            button(ui, refresh, "power_discard", "Discard", true, false).clicked()
        } else {
            refresh_button(ui, refresh)
        };
        if reload {
            self.refresh();
            ui.ctx().request_repaint();
        }
        let plan = Rect::from_min_size(refresh.left_top() - vec2(238.0, 0.0), vec2(226.0, 28.0));
        self.plan_picker(ui, plan, dirty);

        let y = top + 79.0;
        let tab_segments = [
            Segment {
                label: self.profile.groups[0].label,
                width: 102.0,
                enabled: true,
                dot: self.profile.groups[0].changed(),
                tooltip: None,
            },
            Segment {
                label: self.profile.groups[1].label,
                width: 132.0,
                enabled: true,
                dot: self.profile.groups[1].changed(),
                tooltip: None,
            },
            Segment {
                label: self.profile.groups[2].label,
                width: 88.0,
                enabled: true,
                dot: self.profile.groups[2].changed(),
                tooltip: None,
            },
        ];
        if let Some(next_tab) = segmented_control(
            ui,
            "power_tabs",
            pos2(left, y - 15.0),
            30.0,
            &mut self.tab_slide,
            self.tab,
            &tab_segments,
        ) {
            self.tab = next_tab;
            ui.ctx().request_repaint();
        }

        let source_index = usize::from(self.source == Source::Battery);
        let source_w = 92.0 + 78.0 + 6.0;
        let source_segments = [
            Segment {
                label: "Plugged in",
                width: 92.0,
                enabled: !dirty || self.source == Source::PluggedIn,
                dot: false,
                tooltip: (dirty && self.source != Source::PluggedIn)
                    .then_some("Apply or discard changes before switching power source."),
            },
            Segment {
                label: "Battery",
                width: 78.0,
                enabled: !dirty || self.source == Source::Battery,
                dot: false,
                tooltip: (dirty && self.source != Source::Battery)
                    .then_some("Apply or discard changes before switching power source."),
            },
        ];
        if let Some(next_source) = segmented_control(
            ui,
            "power_sources",
            pos2(right - source_w, y - 15.0),
            30.0,
            &mut self.source_slide,
            source_index,
            &source_segments,
        ) {
            let source = if next_source == 0 {
                Source::PluggedIn
            } else {
                Source::Battery
            };
            self.select(self.selected, source);
            ui.ctx().request_repaint();
        }

        let rows = &mut self.profile.groups[self.tab].rows;
        let list_top = top + 106.0;
        let row_h = 68.0;
        let platter = Rect::from_min_size(
            pos2(left, list_top),
            vec2(right - left, rows.len() as f32 * row_h),
        );
        ui.painter().add(grouped_platter_shape(platter));
        for (index, row) in rows.iter_mut().enumerate() {
            let bounds = Rect::from_min_size(
                pos2(left, list_top + index as f32 * row_h),
                vec2(right - left, row_h),
            );
            if edit_row(ui, bounds, row, index == 0) {
                self.notice = None;
                ui.ctx().request_repaint();
            }
        }
        self.footer(ui, footer);
        back_clicked
    }

    fn plan_picker(&mut self, ui: &mut Ui, rect: Rect, dirty: bool) {
        let mut picker = control_ui(ui, "plan", rect, 14);
        if dirty {
            picker.disable();
        }
        let mut selected = self.selected;
        fn plan_label(plan: &Plan) -> Cow<'_, str> {
            if plan.active {
                Cow::Owned(format!("{}  ·  Active", plan.name))
            } else {
                Cow::Borrowed(plan.name.as_str())
            }
        }
        let response = egui::ComboBox::from_id_salt("plans")
            .selected_text(plan_label(&self.plans[selected]).as_ref())
            .width(rect.width())
            .truncate()
            .show_ui(&mut picker, |ui| {
                for (index, plan) in self.plans.iter().enumerate() {
                    ui.selectable_value(&mut selected, index, plan_label(plan).as_ref())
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
        let apply = primary_button(ui, rect, "power_apply", label, count > 0 && error.is_none());
        let restore = Rect::from_center_size(pos2(apply.rect.left() - 59.0, y), vec2(96.0, 32.0));
        if button(ui, restore, "power_restore_all", "Restore all", can_restore, false)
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
        let (message, color): (Cow<'_, str>, Color32) = if let Some((text, color)) = &self.notice {
            (Cow::Borrowed(text.as_str()), *color)
        } else if let Some(error) = error {
            (Cow::Owned(error.to_string()), AMBER)
        } else if count > 0 {
            (
                Cow::Borrowed("Apply saves pending changes across all three tabs."),
                BLUE,
            )
        } else if !self.plans[self.selected].active {
            (
                Cow::Borrowed("This plan takes effect when you activate it in Windows."),
                muted_ink(),
            )
        } else {
            (
                Cow::Borrowed("Higher performance can increase heat and power use."),
                muted_ink(),
            )
        };
        let width = restore.left() - left - 12.0;
        for (index, (line, text, color, font)) in [
            (y - 9.0, context.as_str(), WHITE, sub_bold_font(12.5)),
            (y + 9.0, message.as_ref(), color, reg_font(12.0)),
        ]
        .into_iter()
        .enumerate()
        {
            let clipped = fit_text_with_ellipsis(ui, text, font.clone(), width);
            let bounds =
                ui.painter()
                    .text(pos2(left, line), Align2::LEFT_CENTER, &clipped, font, color);
            if clipped != text {
                ui.interact(
                    bounds,
                    ui.id().with(("power_notice", index)),
                    Sense::hover(),
                )
                .on_hover_text(text);
            }
        }
    }
}

struct Segment<'a> {
    label: &'a str,
    width: f32,
    enabled: bool,
    dot: bool,
    tooltip: Option<&'a str>,
}

fn segmented_control(
    ui: &Ui,
    id_salt: &str,
    left_top: Pos2,
    height: f32,
    slide: &mut motion::Slide,
    selected: usize,
    segments: &[Segment<'_>],
) -> Option<usize> {
    let pad = 3.0;
    let total_w: f32 = segments.iter().map(|s| s.width).sum();
    let track = Rect::from_min_size(left_top, vec2(total_w + pad * 2.0, height));
    paint_glass_capsule(
        ui,
        track,
        GlassMode::CapsulePill,
        Color32::from_rgb(0x1B, 0x1B, 0x1E),
        0.88,
        Color32::from_white_alpha(45),
        0.0,
        0.0,
        Color32::TRANSPARENT,
        1.0,
    );
    let p = ui.painter();

    let inner_top = track.top() + pad;
    let inner_h = height - pad * 2.0;
    let inner_r = inner_h * 0.5;
    let mut seg_rects = [Rect::NOTHING; 3];
    let mut x = track.left() + pad;
    let mut clicked = None;
    let mut hovered_idx = None;
    for (index, seg) in segments.iter().enumerate() {
        let seg_rect = Rect::from_min_size(pos2(x, inner_top), vec2(seg.width, inner_h));
        seg_rects[index] = seg_rect;
        x += seg.width;
        let sense = if seg.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(seg_rect, ui.id().with((id_salt, index)), sense);
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                seg.enabled,
                index == selected,
                seg.label,
            )
        });
        if seg.enabled && index != selected {
            if response.hovered() || response.has_focus() {
                hovered_idx = Some(index);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                clicked = Some(index);
            }
        }
        if let Some(tip) = seg.tooltip {
            response.on_hover_text(tip);
        }
    }

    let time = ui.input(|i| i.time);
    let target = clicked.unwrap_or(selected);
    let pos = slide.position(ui.ctx(), time, target);
    if let Some(idx) = hovered_idx {
        p.rect_filled(seg_rects[idx], inner_r, Color32::from_white_alpha(14));
    }

    let count = segments.len();
    let floor = (pos.floor() as usize).min(count - 1);
    let ceil = (pos.ceil() as usize).min(count - 1);
    let frac = (pos - floor as f32).clamp(0.0, 1.0);
    let thumb = Rect::from_min_max(
        pos2(
            egui::lerp(seg_rects[floor].left()..=seg_rects[ceil].left(), frac),
            inner_top,
        ),
        pos2(
            egui::lerp(seg_rects[floor].right()..=seg_rects[ceil].right(), frac),
            inner_top + inner_h,
        ),
    );
    paint_glass(
        ui,
        thumb,
        GlassSpec {
            mode: GlassMode::SegmentedThumb,
            corner_radius: inner_r,
            bevel: 4.0,
            dispersion: 0.9,
            press: 0.0,
            hover: 0.20,
            tint: Color32::from_rgb(0x34, 0x34, 0x38),
            tint_opacity: 0.78,
            rim: Color32::from_white_alpha(150),
            backdrop_a: Color32::from_rgb(0x1E, 0x1E, 0x22),
            backdrop_b: Color32::from_rgb(0x46, 0x46, 0x4C),
            backdrop_split: 0.5,
            focus: Color32::TRANSPARENT,
            alpha: 1.0,
        },
    );

    for (index, seg) in segments.iter().enumerate() {
        let proximity = (1.0 - (pos - index as f32).abs()).clamp(0.0, 1.0);
        let ink = if !seg.enabled {
            tertiary_label()
        } else {
            muted_ink().lerp_to_gamma(WHITE, proximity)
        };
        let text_offset = if seg.dot { -4.0 } else { 0.0 };
        p.text(
            seg_rects[index].center() + vec2(text_offset, 0.0),
            Align2::CENTER_CENTER,
            seg.label,
            sub_bold_font(12.2),
            ink,
        );
        if seg.dot {
            p.circle_filled(
                pos2(seg_rects[index].right() - 8.5, seg_rects[index].center().y),
                2.5,
                BLUE,
            );
        }
    }
    clicked
}

fn control_ui(ui: &mut Ui, label: &str, rect: Rect, corner_radius: u8) -> Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("power_control", label))
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = rect.height();
    child.spacing_mut().slider_width = rect.width() - 58.0;
    apply_glass_widget_visuals(child.visuals_mut(), corner_radius);
    child
}

fn edit_row(ui: &mut Ui, rect: Rect, row: &mut Row, is_first: bool) -> bool {
    let setting = row.setting;
    let y = rect.center().y;
    let x = rect.left() + 16.0;
    let right = rect.right() - 16.0;
    let control = Rect::from_min_size(pos2(right - 278.0, y - 14.0), vec2(196.0, 28.0));
    let width = control.left() - x - 10.0;
    let painter = ui.painter();
    if !is_first {
        painter.hline(
            x..=right,
            rect.top(),
            Stroke::new(1.0_f32, separator_color()),
        );
    }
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
        muted_ink(),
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
    let mut color = muted_ink();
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
            Rect::from_center_size(pos2(rect.left() + 6.0, y), vec2(2.5, 34.0)),
            1.25,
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
    let mut child = control_ui(ui, setting.label, control, 12);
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
    let reset = Rect::from_center_size(pos2(right - 34.0, y), vec2(68.0, 26.0));
    if values.changed() {
        if button(ui, reset, ("power_row_reset", setting.label), "Revert", true, false).clicked() {
            values.draft = values.current;
        }
    } else if values.current != values.original
        && button(ui, reset, ("power_row_reset", setting.label), "Restore", true, false).clicked()
    {
        values.draft = values.original;
    }
    previous != values.draft
}
