use super::{motion, paint_line, reg_font, Page, Prompt, Row, Sort, PAD_X, SECONDARY_LABEL};
use crate::app::{bold_font, last_toolbar_action, refresh_action, tweak_pc, SYSTEM_BLUE};
use crate::icons::{draw_category_icon, draw_close_icon, sf_symbol_font, SF_TRASH};
use crate::model::Category;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui};

const WHITE: Color32 = Color32::WHITE;
const MUTED: Color32 = Color32::from_gray(156);
const RED: Color32 = Color32::from_rgb(255, 100, 95);

impl Page {
    pub(super) fn header(&mut self, ui: &mut Ui, card: Rect, active: bool, angle: f32) -> bool {
        let start = card.left_top() + vec2(PAD_X, 35.);
        draw_category_icon(
            ui.painter(),
            Rect::from_center_size(start + vec2(11., 0.), vec2(22., 22.)),
            Category::Apps,
            1.,
        );
        let title = ui.painter().text(
            start + vec2(31., -1.),
            Align2::LEFT_CENTER,
            "Apps",
            bold_font(24.),
            WHITE,
        );
        ui.painter().text(
            title.right_center() + vec2(9., 2.),
            Align2::LEFT_CENTER,
            self.visible.len().to_string(),
            reg_font(14.),
            SECONDARY_LABEL,
        );
        let back = last_toolbar_action(card, 96.);
        let refresh = Rect::from_min_size(back.left_top() - vec2(96., 0.), vec2(86., 28.));
        if tweak_pc::back_button(ui, back, "Storage", active) {
            return true;
        }
        if refresh_action(
            ui,
            refresh,
            "Refresh",
            active && !self.catalog.loading,
            angle,
        ) {
            self.notice = None;
            self.refresh(ui.ctx());
        }
        let search = Rect::from_min_size(refresh.left_top() - vec2(238., 1.), vec2(228., 30.));
        if search_box(ui, search, &mut self.query, active) {
            self.filter(true);
        }

        let y = card.top() + 77.;
        let name = Rect::from_min_size(pos2(start.x + 24., y - 13.), vec2(66., 26.));
        let size = Rect::from_min_size(pos2(card.right() - PAD_X - 171., y - 13.), vec2(54., 26.));
        ui.painter().text(
            pos2(card.left() + 310., y),
            Align2::LEFT_CENTER,
            "Publisher",
            bold_font(12.),
            MUTED,
        );
        if self.all_drives {
            ui.painter().text(
                pos2(card.left() + 472., y),
                Align2::CENTER_CENTER,
                "Drive",
                bold_font(12.),
                MUTED,
            );
        }
        let by_name = matches!(self.sort, Sort::Name | Sort::ReverseName);
        if sort_button(ui, name, "Name", by_name, self.sort == Sort::Name, active) {
            self.sort = if self.sort == Sort::Name {
                Sort::ReverseName
            } else {
                Sort::Name
            };
            self.filter(true);
        }
        if sort_button(
            ui,
            size,
            "Size",
            !by_name,
            self.sort == Sort::Smallest,
            active,
        ) {
            self.sort = if self.sort == Sort::Largest {
                Sort::Smallest
            } else {
                Sort::Largest
            };
            self.filter(true);
        }
        ui.painter().hline(
            start.x..=card.right() - PAD_X,
            y + 16.,
            Stroke::new(1_f32, Color32::from_gray(37)),
        );
        false
    }

    pub(super) fn list(&mut self, ui: &mut Ui, list: Rect, active: bool) {
        if self.visible.is_empty() {
            let label = if self.catalog.loading {
                "Looking for installed apps…"
            } else if !self.query.is_empty() {
                "No matching apps"
            } else if !self.all_drives {
                "No apps found on this drive"
            } else {
                "No installed apps found"
            };
            ui.painter().text(
                list.center(),
                Align2::CENTER_CENTER,
                label,
                reg_font(14.),
                SECONDARY_LABEL,
            );
            return;
        }
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("installed_list")
                .max_rect(list),
        );
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        pane.spacing_mut().item_spacing.y = 0.;
        let mut scroll = egui::ScrollArea::vertical()
            .min_scrolled_height(0.)
            .enable_scrolling(active);
        if std::mem::take(&mut self.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(&mut pane, 42., self.visible.len(), |ui, range| {
            for &index in &self.visible[range] {
                let row = &mut self.catalog.rows[index];
                if !row.requested_icon {
                    row.requested_icon = true;
                    if let Some(sender) = &self.catalog.icons {
                        let _ = sender.send((index, row.app.clone()));
                    }
                }
                let (_, bounds) = ui.allocate_space(vec2(list.width() - 8., 42.));
                let id = ui.id().with((row.app.scope(), row.app.identity()));
                if app_row(ui, bounds, row, id, active, self.all_drives) {
                    self.sheet.present(Prompt::uninstall(row));
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    pub(super) fn drive_filter(&mut self, ui: &Ui, rect: Rect, active: bool) {
        let id = ui.id().with("apps_drive");
        let p = ui.painter();
        p.rect_filled(rect, 15., Color32::from_gray(41));
        let t = motion::control(ui.ctx(), id, self.all_drives);
        let start = rect.left_top() + vec2(3. + 48. * t, 3.);
        p.rect_filled(
            Rect::from_min_size(start, vec2(48. + 36. * t, 24.)),
            12.,
            Color32::from_gray(72),
        );
        let left = rect.with_max_x(rect.left() + 51.);
        let right = rect.with_min_x(left.right());
        for (target, all) in [(left, false), (right, true)] {
            let label = if all { "All drives" } else { &self.drive };
            let response = ui.interact(
                target,
                id.with(all),
                if active {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    active,
                    self.all_drives == all,
                    label,
                )
            });
            let hover = motion::control(
                ui.ctx(),
                response.id,
                active && (response.hovered() || response.has_focus()),
            );
            let ink = MUTED.lerp_to_gamma(WHITE, hover.max(if all { t } else { 1. - t }));
            p.text(
                target.center(),
                Align2::CENTER_CENTER,
                label,
                bold_font(12.2),
                ink,
            );
            if active
                && response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                && self.all_drives != all
            {
                self.all_drives = all;
                self.filter(true);
            }
        }
    }
}

fn search_box(ui: &mut Ui, rect: Rect, query: &mut String, active: bool) -> bool {
    let id = ui.id().with("apps_search");
    let focused = active && ui.memory(|m| m.has_focus(id));
    let t = motion::control(ui.ctx(), id.with("focus"), focused);
    let p = ui.painter().clone();
    p.rect_filled(rect, 15., Color32::from_rgb(29, 29, 32));
    p.rect_stroke(
        rect,
        15.,
        Stroke::new(
            1. + t * 0.5,
            Color32::from_gray(48).lerp_to_gamma(SYSTEM_BLUE, t),
        ),
        StrokeKind::Inside,
    );
    let lens = rect.left_center() + vec2(15., -1.);
    let stroke = Stroke::new(1.6_f32, MUTED.lerp_to_gamma(WHITE, t));
    p.circle_stroke(lens, 4.6, stroke);
    p.line_segment([lens + vec2(3.4, 3.4), lens + vec2(7., 7.)], stroke);
    let edit = rect.shrink2(vec2(29., 3.));
    let response = ui.put(
        edit,
        egui::TextEdit::singleline(query)
            .id(id)
            .font(reg_font(12.8))
            .text_color(WHITE)
            .hint_text(egui::RichText::new("Search apps").color(MUTED))
            .frame(false)
            .interactive(active)
            .margin(0.)
            .vertical_align(egui::Align::Center)
            .desired_width(edit.width())
            .char_limit(128),
    );
    if !query.is_empty() {
        let clear = Rect::from_center_size(rect.right_center() - vec2(15., 0.), vec2(24., 24.));
        let response = ui.interact(
            clear,
            id.with("clear"),
            if active {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        draw_close_icon(
            &p,
            clear.center(),
            10.,
            if response.hovered() { WHITE } else { MUTED },
        );
        if active
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            query.clear();
            ui.memory_mut(|m| m.request_focus(id));
            return true;
        }
    }
    response.changed()
}

fn sort_button(
    ui: &Ui,
    rect: Rect,
    label: &str,
    selected: bool,
    ascending: bool,
    active: bool,
) -> bool {
    let id = ui.id().with(("apps_sort", label));
    let response = ui.interact(
        rect,
        id,
        if active {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, active, label));
    let hover = motion::control(
        ui.ctx(),
        id.with("hover"),
        active && (response.hovered() || response.has_focus()),
    );
    let amount = motion::control(ui.ctx(), id.with("sort"), selected);
    let color = MUTED
        .lerp_to_gamma(SYSTEM_BLUE, amount)
        .lerp_to_gamma(WHITE, hover);
    let label = ui.painter().text(
        rect.left_center() + vec2(4., 0.),
        Align2::LEFT_CENTER,
        label,
        bold_font(12.),
        color,
    );
    let center = label.right_center() + vec2(10., 0.);
    let dy = 1.7 * (1. - 2. * motion::control(ui.ctx(), id.with("up"), ascending));
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-3.5, -dy),
            center + vec2(0., dy),
            center + vec2(3.5, -dy),
        ],
        Stroke::new(1.5_f32, color.gamma_multiply(amount.max(hover))),
    ));
    active
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}

fn app_row(ui: &Ui, rect: Rect, row: &Row, id: Id, active: bool, show_drive: bool) -> bool {
    let p = ui.painter();
    let center = rect.center().y;
    let left = rect.left() + 8.;
    let right = rect.right();
    let action = Rect::from_center_size(pos2(right - 46., center), vec2(92., 32.));
    let enabled = active && row.app.can_remove();
    let remove = ui.interact(
        action,
        id.with("uninstall"),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    remove.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            enabled,
            format!("Uninstall {}", row.app.name),
        )
    });
    let hover = motion::control(
        ui.ctx(),
        id.with("hover"),
        active && (ui.rect_contains_pointer(rect) || remove.has_focus()),
    );
    p.rect_filled(
        rect.shrink2(vec2(0., 2.)),
        10.,
        Color32::from_white_alpha((15. * hover) as u8),
    );
    p.hline(
        left..=right,
        rect.bottom(),
        Stroke::new(1_f32, Color32::from_gray(28)),
    );
    if let Some(image) = &row.texture {
        let icon = Rect::from_center_size(pos2(left + 10., center), vec2(20., 20.));
        p.image(
            image.id(),
            icon,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            WHITE,
        );
    }
    paint_line(
        p,
        pos2(left + 28., center),
        Align2::LEFT_CENTER,
        &row.app.name,
        bold_font(13.6),
        WHITE,
        239.,
    );
    let publisher = if row.app.publisher.is_empty() {
        "—"
    } else {
        &row.app.publisher
    };
    paint_line(
        p,
        pos2(left + 282., center),
        Align2::LEFT_CENTER,
        publisher,
        reg_font(12.2),
        MUTED,
        if show_drive { 130. } else { 177. },
    );
    if show_drive {
        let drive = row.app.drive().unwrap_or("—").to_ascii_uppercase();
        p.text(
            pos2(left + 444., center),
            Align2::CENTER_CENTER,
            drive,
            reg_font(12.2),
            MUTED,
        );
    }
    ui.interact(
        rect.with_max_x(right - 205.),
        id.with("info"),
        Sense::hover(),
    )
    .on_hover_ui(|ui| {
        ui.label(&row.app.name);
        if !row.app.publisher.is_empty() {
            ui.label(&row.app.publisher);
        }
        if !row.app.version.is_empty() {
            ui.label(format!("Version {}", row.app.version));
        }
        ui.label(row.app.scope());
        if let Some(path) = &row.app.folder {
            ui.label(path.display().to_string());
        }
    });
    let ink = if row.size.is_some() {
        Color32::from_gray(220)
    } else {
        SECONDARY_LABEL
    };
    let (size, _) = paint_line(
        p,
        pos2(right - 121., center),
        Align2::RIGHT_CENTER,
        &row.size_label(),
        reg_font(12.8),
        ink,
        84.,
    );
    let source = if row.app.estimate.is_some() {
        "Estimated size reported by Windows"
    } else if row.size.is_some() {
        "Measured installation folder"
    } else {
        "Size unavailable"
    };
    ui.interact(size, id.with("size"), Sense::hover())
        .on_hover_text(source);

    let hot = motion::control(
        ui.ctx(),
        id.with("button"),
        enabled && (remove.hovered() || remove.has_focus()),
    );
    let press = motion::control(
        ui.ctx(),
        id.with("press"),
        enabled && remove.is_pointer_button_down_on(),
    );
    let ink = if row.app.can_remove() {
        RED.lerp_to_gamma(WHITE, 0.28 * hot)
    } else {
        SECONDARY_LABEL
    };
    let scale = 1. - 0.055 * press;
    p.text(
        action.center() - vec2(30. * scale, 0.),
        Align2::CENTER_CENTER,
        SF_TRASH,
        sf_symbol_font(12.5 * scale),
        ink,
    );
    p.text(
        action.center() + vec2(11. * scale, 0.),
        Align2::CENTER_CENTER,
        "Uninstall",
        bold_font(12.4 * scale),
        ink,
    );
    if !row.app.can_remove() {
        remove.on_hover_text("This uninstall command needs Windows Settings.");
        return false;
    }
    enabled
        && remove
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}
