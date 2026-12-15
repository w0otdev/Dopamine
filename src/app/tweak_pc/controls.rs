use super::{
    bold_font, fit_text_with_ellipsis, motion, reg_font, sub_bold_font, AMBER, BLUE, GREEN, MUTED,
    WHITE,
};
use crate::icons::{draw_check_icon, draw_close_icon};
use crate::tweaks::{Pick, Risk, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui};

const RED: Color32 = Color32::from_rgb(255, 140, 143);

pub(super) fn loading(ui: &Ui, center: Pos2, time: f64, label: &str, fraction: f32) {
    let p = ui.painter();
    for index in 0..12 {
        let angle = index as f32 * std::f32::consts::TAU / 12.0 + time as f32 * 4.;
        let direction = vec2(angle.cos(), angle.sin());
        let origin = center - vec2(0., 15.);
        p.line_segment(
            [origin + direction * 11., origin + direction * 16.],
            Stroke::new(2.5_f32, BLUE.gamma_multiply((index as f32 + 1.) / 12.)),
        );
    }
    p.text(
        center + vec2(0., 22.),
        Align2::CENTER_CENTER,
        label,
        sub_bold_font(14.),
        WHITE,
    );
    if fraction > 0.0 {
        let track = Rect::from_center_size(center + vec2(0., 46.), vec2(205., 4.));
        p.rect_filled(track, 2, Color32::from_white_alpha(22));
        p.rect_filled(
            Rect::from_min_size(track.min, vec2(track.width() * fraction, 4.)),
            2,
            BLUE,
        );
    }
    ui.ctx().request_repaint();
}

fn switch(ui: &Ui, id: egui::Id, center: Pos2, on: bool, changed: bool) {
    let t = motion::control(ui.ctx(), id.with("switch"), on);
    let p = ui.painter();
    let track = Rect::from_center_size(center, vec2(34., 19.));
    let color = if changed { BLUE } else { GREEN };
    p.rect_filled(
        track,
        10,
        Color32::from_gray(77).blend(color.gamma_multiply(t)),
    );
    p.circle_filled(center + vec2(-7.5 + t * 15., 0.), 6.6, WHITE);
}

fn choice(ui: &mut Ui, rect: Rect, id: egui::Id, row: &mut Row, selected: Option<usize>) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = rect.height();
    let label = selected.map_or("Mixed", |i| row.options[i]);
    egui::ComboBox::from_id_salt("option")
        .width(rect.width())
        .selected_text(
            egui::RichText::new(label)
                .font(sub_bold_font(12.2))
                .color(if row.selected.is_some() { BLUE } else { WHITE }),
        )
        .truncate()
        .show_ui(&mut child, |ui| {
            for (i, option) in row.options.iter().enumerate() {
                if ui.selectable_label(Some(i) == selected, *option).clicked() {
                    row.selected = (Some(i) != row.active()).then_some(Pick::Set(i));
                }
            }
        });
}

fn checkbox(ui: &Ui, center: Pos2, amount: f32, hover: f32) {
    let rect = Rect::from_center_size(center, vec2(17., 17.));
    let p = ui.painter();
    let border = MUTED
        .gamma_multiply(0.6 + 0.4 * hover)
        .lerp_to_gamma(BLUE, amount);
    p.rect_filled(rect, 5, BLUE.gamma_multiply(amount));
    p.rect_stroke(
        rect,
        5,
        Stroke::new(1.3_f32, border),
        egui::StrokeKind::Inside,
    );
    if amount > 0.0 {
        draw_check_icon(
            p,
            center,
            10. * amount,
            super::super::SELECTED_INK.gamma_multiply(amount),
        );
    }
}

pub(super) fn setting(ui: &mut Ui, rect: Rect, index: usize, row: &mut Row, backups: bool) -> bool {
    let before = row.selected;
    let active = row.active();
    let blocked = row.blocked.is_some();
    let custom = row.risk == Risk::Preference;
    let undo =
        backups || before == Some(Pick::Undo) || (!custom && active.is_some() && row.restorable());
    let dropdown = !blocked && !undo && custom && row.options != ["Off", "On"];
    let available = !blocked && (undo || custom || active.is_none());
    let clickable = available && !dropdown;
    let id = ui.id().with(("setting", index));
    let response = ui.interact(
        rect,
        id,
        if clickable {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            available,
            before.is_some(),
            &row.title,
        )
    });
    let hot = response.hovered() || response.has_focus();
    let hover = motion::control(ui.ctx(), id.with("hover"), hot && available);
    if clickable && hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if clickable && response.clicked() {
        row.selected = if before.is_some() {
            None
        } else if undo {
            Some(Pick::Undo)
        } else if custom {
            Some(Pick::Set(usize::from(active != Some(1))))
        } else {
            Some(Pick::Set(0))
        };
    }
    response.on_hover_ui(|ui| {
        ui.set_max_width(460.);
        ui.label(row.details());
        if !blocked {
            match row.risk {
                Risk::High => {
                    ui.colored_label(RED, "High risk");
                }
                Risk::Moderate => {
                    ui.colored_label(AMBER, "Moderate risk");
                }
                Risk::Safe | Risk::Preference => {}
            }
            if row.admin() {
                ui.label("Requires administrator access");
            }
        }
    });

    let picked = row.selected;
    let t = motion::control(ui.ctx(), id.with("picked"), picked.is_some());
    let accent = if picked == Some(Pick::Undo) {
        AMBER
    } else {
        BLUE
    };
    let p = ui.painter();
    let y = rect.center().y;
    let left = rect.left() + 8.;
    let right = rect.right() - 8.;
    p.hline(
        left..=right,
        rect.bottom(),
        Stroke::new(1.0_f32, Color32::from_white_alpha(12)),
    );
    let fill =
        Color32::from_white_alpha((10. * hover) as u8).blend(accent.gamma_multiply(0.08 * t));
    p.rect_filled(rect.shrink2(vec2(0., 1.)), 7, fill);
    if t > 0.0 {
        p.rect_filled(
            Rect::from_center_size(pos2(rect.left() + 1., y), vec2(2., 25. * t)),
            1,
            accent.gamma_multiply(t),
        );
    }

    let control_width = if dropdown {
        134.
    } else if blocked || undo || active.is_some() && !custom {
        92.
    } else {
        54.
    };
    let width = right - left - control_width;
    let risk = if !blocked && row.risk == Risk::High {
        Some(("High risk", RED))
    } else if picked.is_some() && row.risk == Risk::Moderate {
        Some(("Moderate risk", AMBER))
    } else {
        None
    };
    let mut title_width = width;
    if let Some((label, ink)) = risk {
        let note = p.text(
            pos2(left + width, y - 9.),
            Align2::RIGHT_CENTER,
            label,
            sub_bold_font(11.5),
            ink,
        );
        title_width -= note.width() + 10.;
    }
    let title = fit_text_with_ellipsis(ui, &row.title, bold_font(13.1), title_width);
    p.text(
        pos2(left, y - 9.),
        Align2::LEFT_CENTER,
        title,
        bold_font(13.1),
        if blocked { MUTED } else { WHITE },
    );
    let detail = row.blocked.as_deref().unwrap_or(row.detail);
    let line = fit_text_with_ellipsis(
        ui,
        detail.lines().next().unwrap_or_default(),
        reg_font(12.),
        width,
    );
    p.text(
        pos2(left, y + 9.),
        Align2::LEFT_CENTER,
        line,
        reg_font(12.),
        MUTED,
    );

    let display = match picked {
        Some(Pick::Set(i)) => Some(i),
        _ => active,
    };
    if dropdown {
        choice(
            ui,
            Rect::from_min_size(pos2(right - 120., y - 12.), vec2(120., 24.)),
            id,
            row,
            display,
        );
    } else if !undo && !blocked && custom && display.is_some() {
        switch(
            ui,
            id,
            pos2(right - 18., y),
            display == Some(1),
            picked.is_some(),
        );
    } else if !undo && !blocked && !custom && active.is_none() {
        checkbox(ui, pos2(right - 17., y), t, hover);
    } else {
        let (label, ink) = match picked {
            Some(Pick::Undo) => ("Restore", AMBER),
            Some(Pick::Set(i)) => (row.options[i], BLUE),
            None if blocked => ("Unavailable", MUTED),
            None if undo => ("Restore", AMBER),
            None if custom => ("Mixed", MUTED),
            None => ("Active", GREEN),
        };
        let remove = picked.is_some();
        let offset = if remove { 22. } else { 0. };
        p.text(
            pos2(right - offset, y),
            Align2::RIGHT_CENTER,
            label,
            sub_bold_font(12.3),
            ink,
        );
        if remove {
            draw_close_icon(
                p,
                pos2(right - 5., y),
                9.,
                MUTED.lerp_to_gamma(WHITE, hover),
            );
        }
    }
    before != row.selected
}
