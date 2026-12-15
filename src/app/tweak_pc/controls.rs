use super::{
    apply_glass_widget_visuals, bold_font, combo_chevron, fit_text_with_ellipsis, motion, muted_ink,
    reg_font, sub_bold_font, system_fill, tertiary_fill,
    tertiary_label, AMBER, BLUE, RED, WHITE,
};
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

pub(super) fn switch(ui: &Ui, id: egui::Id, center: Pos2, on: bool, hovered: bool, pressed: bool, enabled: bool) {
    let alpha = if enabled { 1.0 } else { 0.35 };
    let t = motion::control(ui.ctx(), id.with("switch"), on);
    let press = motion::control(ui.ctx(), id.with("switch_press"), pressed);
    let p = ui.painter();
    let track = Rect::from_center_size(center, vec2(52., 24.));
    let active_color = BLUE;
    p.rect_filled(track, 12.0, system_fill().blend(active_color.gamma_multiply(t)).gamma_multiply(alpha));
    p.rect_stroke(
        track,
        12.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(if hovered { 18 } else { 10 })),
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
            alpha,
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
        .icon(|ui, r, v, open, _| combo_chevron(ui, r, v, open))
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

pub(super) fn setting(
    ui: &mut Ui,
    rect: Rect,
    index: usize,
    row: &mut Row,
    backups: bool,
) -> bool {
    let before = row.selected;
    let active = row.active();
    let blocked = row.blocked.is_some();
    let custom = row.risk == Risk::Preference;
    let undo =
        backups || before == Some(Pick::Undo) || (!custom && active.is_some() && row.revertible());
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
    let p = ui.painter();
    let y = rect.center().y;
    let left = rect.left() + 16.;
    let right = rect.right() - 16.;
    p.rect_filled(rect.shrink2(vec2(4., 2.)), 10.0, Color32::from_white_alpha((18. * hover + 10. * f32::from(picked.is_some())) as u8));

    let control_width = if dropdown { 134. } else { 72. };
    let width = right - left - control_width;
    // Always shown (not only when picked) so rows never reflow when toggled.
    let risk = match row.risk {
        Risk::High if !blocked => Some(("High risk", RED)),
        Risk::Moderate if !blocked => Some(("Moderate risk", AMBER)),
        _ => None,
    };
    let mut text_width = width;
    if let Some((label, ink)) = risk {
        // Fixed column so tags line up across rows.
        let edge = right - control_width - 96.;
        p.text(pos2(edge, y), Align2::LEFT_CENTER, label, sub_bold_font(12.2), ink);
        text_width = edge - left - 16.;
    }
    let muted = muted_ink();
    let tertiary = tertiary_label();
    let title = fit_text_with_ellipsis(ui, &row.title, bold_font(13.1), text_width);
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
        text_width,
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
    } else if custom && !undo && !blocked && display.is_none() {
        p.text(pos2(right, y), Align2::RIGHT_CENTER, "Mixed", sub_bold_font(12.2), muted);
    } else {
        // One control everywhere: the switch shows the state the PC will have after Apply.
        let on = if custom && !undo {
            display == Some(1)
        } else {
            match picked {
                Some(Pick::Undo) => false,
                Some(Pick::Set(_)) => true,
                None => undo || active.is_some(),
            }
        };
        switch(ui, id, pos2(right - 26., y), on, hot && clickable, down && clickable, clickable);
    }
    before != row.selected
}