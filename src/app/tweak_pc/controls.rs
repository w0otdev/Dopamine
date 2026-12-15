use super::{
    apply_glass_widget_visuals, bold_font, fit_text_with_ellipsis, motion, muted_ink,
    paint_capsule_badge, paint_top_specular, reg_font, separator_color, sub_bold_font,
    system_fill, tertiary_fill, tertiary_label, AMBER, BLUE, GREEN, RED, SYSTEM_GRAY2, WHITE,
};
use crate::icons::{draw_check_icon, draw_close_icon};
use crate::tweaks::{Pick, Risk, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui};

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
        let track = Rect::from_center_size(center + vec2(0., 46.), vec2(205., 5.));
        p.rect_filled(track, 2.5, tertiary_fill());
        p.rect_filled(
            Rect::from_min_size(track.min, vec2(track.width() * fraction, 5.)),
            2.5,
            BLUE,
        );
    }
    ui.ctx().request_repaint();
}

fn switch(ui: &Ui, id: egui::Id, center: Pos2, on: bool, changed: bool, hovered: bool, pressed: bool) {
    let t = motion::control(ui.ctx(), id.with("switch"), on);
    let press = motion::control(ui.ctx(), id.with("switch_press"), pressed);
    let p = ui.painter();
    let track = Rect::from_center_size(center, vec2(52., 24.));
    let active_color = if changed { BLUE } else { GREEN };
    p.rect_filled(track, 12.0, system_fill().blend(active_color.gamma_multiply(t)));
    p.rect_stroke(
        track,
        12.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(if hovered { 40 } else { 24 })),
        egui::StrokeKind::Inside,
    );

    let thumb_w = 30.0 + 3.5 * press;
    let thumb_h = 20.0 + 1.5 * press;
    let thumb_r = thumb_h * 0.5;
    let thumb_x = egui::lerp(
        track.left() + 2.0 + thumb_w * 0.5..=track.right() - 2.0 - thumb_w * 0.5,
        t,
    );
    let thumb = Rect::from_center_size(pos2(thumb_x, center.y), vec2(thumb_w, thumb_h));
    crate::glass_ui::paint_glass(
        ui,
        thumb,
        crate::glass_ui::GlassSpec {
            mode: crate::glass_ui::GlassMode::SwitchDroplet,
            corner_radius: thumb_r,
            bevel: 4.5,
            dispersion: 1.15 + 0.45 * press,
            press,
            hover: f32::from(hovered),
            tint: WHITE,
            tint_opacity: 0.92,
            rim: Color32::WHITE,
            backdrop_a: Color32::from_rgb(0x3A, 0x3A, 0x3E),
            backdrop_b: active_color,
            backdrop_split: t,
            focus: Color32::TRANSPARENT,
            alpha: 1.0,
        },
    );
}

fn choice(ui: &mut Ui, rect: Rect, id: egui::Id, row: &mut Row, selected: Option<usize>) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = rect.height();
    apply_glass_widget_visuals(child.visuals_mut(), 12);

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
    let rect = Rect::from_center_size(center, vec2(18., 18.));
    let p = ui.painter();
    let border = SYSTEM_GRAY2
        .lerp_to_gamma(WHITE.gamma_multiply(0.75), hover * 0.5)
        .lerp_to_gamma(BLUE, amount);
    p.rect_filled(rect, 5.5, BLUE.gamma_multiply(amount));
    p.rect_stroke(
        rect,
        5.5,
        Stroke::new(1.5_f32, border),
        egui::StrokeKind::Inside,
    );
    if amount > 0.0 {
        paint_top_specular(p, rect, 5.5, (52.0 * amount) as u8);
        draw_check_icon(
            p,
            center,
            10.5 * amount,
            WHITE.gamma_multiply(amount),
        );
    }
}

pub(super) fn setting(
    ui: &mut Ui,
    rect: Rect,
    index: usize,
    row: &mut Row,
    backups: bool,
    is_first: bool,
) -> bool {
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
    let down = response.is_pointer_button_down_on();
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
    let left = rect.left() + 16.;
    let right = rect.right() - 16.;
    if !is_first {
        p.hline(
            left..=right,
            rect.top(),
            Stroke::new(1.0_f32, separator_color()),
        );
    }
    let fill =
        Color32::from_white_alpha((12. * hover) as u8).blend(accent.gamma_multiply(0.11 * t));
    p.rect_filled(rect.shrink2(vec2(4., 2.)), 8.0, fill);
    if t > 0.0 {
        p.rect_filled(
            Rect::from_center_size(pos2(rect.left() + 6., y), vec2(2.5, 24. * t)),
            1.25,
            accent.gamma_multiply(t),
        );
    }

    let control_width = if dropdown {
        134.
    } else if blocked || undo || active.is_some() && !custom {
        96.
    } else {
        72.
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
        let badge = paint_capsule_badge(
            p,
            pos2(left + width, y - 9.),
            label,
            sub_bold_font(10.8),
            ink,
            ink.gamma_multiply(0.16),
            ink.gamma_multiply(0.35),
        );
        title_width -= badge.width() + 8.;
    }
    let muted = muted_ink();
    let tertiary = tertiary_label();
    let title = fit_text_with_ellipsis(ui, &row.title, bold_font(13.1), title_width);
    p.text(
        pos2(left, y - 9.),
        Align2::LEFT_CENTER,
        title,
        bold_font(13.1),
        if blocked { tertiary } else { WHITE },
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
        if blocked { tertiary } else { muted },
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
            pos2(right - 26., y),
            display == Some(1),
            picked.is_some(),
            hot,
            down,
        );
    } else if !undo && !blocked && !custom && active.is_none() {
        checkbox(ui, pos2(right - 9., y), t, hover);
    } else {
        let (label, ink) = match picked {
            Some(Pick::Undo) => ("Restore", AMBER),
            Some(Pick::Set(i)) => (row.options[i], BLUE),
            None if blocked => ("Unavailable", tertiary),
            None if undo => ("Restore", AMBER),
            None if custom => ("Mixed", muted),
            None => ("Active", GREEN),
        };
        let remove = picked.is_some();
        let offset = if remove { 22. } else { 0. };
        p.text(
            pos2(right - offset, y),
            Align2::RIGHT_CENTER,
            label,
            sub_bold_font(12.2),
            ink,
        );
        if remove {
            draw_close_icon(
                p,
                pos2(right - 6., y),
                9.,
                muted.lerp_to_gamma(WHITE, hover),
            );
        }
    }
    before != row.selected
}
