use super::{
    bold_font, dropdown, motion, muted_ink, paint_line, reg_font, sub_bold_font, system_fill,
    tertiary_label, AMBER, BLUE, RED, WHITE,
};
use crate::tweaks::{Pick, Risk, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui};

/// The three lanes use the storage matrix's dot pitch. During discovery the
/// head crosses a row and folds back along the next. Writes fill the same
/// cells according to verified progress, without swapping widgets.
pub(super) fn loading(ui: &Ui, center: Pos2, time: f64, fraction: Option<f32>) {
    const COLUMNS: usize = 23;
    const ROWS: usize = 3;
    const COUNT: usize = COLUMNS * ROWS;
    let painter = ui.painter();
    let origin = center - vec2((COLUMNS - 1) as f32 * 3.0, 16.0);
    let moving = motion::animations_enabled();
    let head = ((time * 48.0) % COUNT as f64) as f32;
    let id = ui.id().with("loader");
    let determined = motion::control(ui.ctx(), id.with("measured"), fraction.is_some());
    let progress = motion::value(ui.ctx(), id.with("fraction"), fraction.unwrap_or_default());
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let lane = if row % 2 == 0 {
                column
            } else {
                COLUMNS - 1 - column
            };
            let index = row * COLUMNS + lane;
            let distance = (head - index as f32).rem_euclid(COUNT as f32);
            let trail = if !moving {
                0.35
            } else if determined >= 1.0 || distance >= 24.0 {
                0.0
            } else {
                motion::snappy_ease(distance / 5.0) * (1.0 - distance / 24.0).powi(2)
            };
            let filled = (progress * COLUMNS as f32 - column as f32).clamp(0.0, 1.0);
            let light = egui::lerp(trail..=filled, determined);
            let pos = origin + vec2(column as f32 * 6.0, row as f32 * 6.0);
            let color = Color32::from_rgb(43, 47, 54)
                .lerp_to_gamma(BLUE, light)
                .lerp_to_gamma(WHITE, 0.32 * light.powi(3));
            painter.rect_filled(Rect::from_center_size(pos, vec2(3.5, 3.5)), 1.0, color);
        }
    }
    if moving && determined < 1.0 {
        ui.ctx().request_repaint();
    }
}

pub(super) fn switch(
    ui: &Ui,
    id: egui::Id,
    center: Pos2,
    t: f32,
    hovered: bool,
    pressed: bool,
    enabled: bool,
) {
    let alpha = if enabled { 1.0 } else { 0.35 };
    let press = motion::control(ui.ctx(), id.with("switch_press"), pressed);
    let hover = motion::control(ui.ctx(), id.with("switch_hover"), hovered);
    let p = ui.painter();
    let track = Rect::from_center_size(center, vec2(52., 24.));
    let active_color = BLUE;
    p.rect_filled(
        track,
        12.0,
        system_fill()
            .blend(active_color.gamma_multiply(t))
            .gamma_multiply(alpha),
    );
    p.rect_stroke(
        track,
        12.0,
        Stroke::new(
            1.0_f32,
            Color32::from_white_alpha((10.0 + 8.0 * hover) as u8),
        ),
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
            hover,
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

fn choice(ui: &Ui, rect: Rect, id: egui::Id, row: &mut Row, selected: Option<usize>, active: bool) {
    let label = selected.map_or("Mixed", |i| row.options[i]);
    if let Some(i) = dropdown(
        ui,
        rect,
        id.with("option"),
        label,
        row.options,
        selected,
        active,
        None,
    ) {
        row.selected = (Some(i) != row.active()).then_some(Pick::Set(i));
    }
}
pub(super) fn setting(
    ui: &mut Ui,
    rect: Rect,
    index: usize,
    row: &mut Row,
    backups: bool,
    interactive: bool,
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
        if interactive && clickable {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            interactive && available,
            before.is_some(),
            &row.title,
        )
    });
    let hot = interactive && (response.hovered() || response.has_focus());
    let down = interactive && response.is_pointer_button_down_on();
    let hover = motion::control(ui.ctx(), id.with("hover"), hot && available);
    if clickable && hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if interactive && clickable && response.clicked() {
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
    if interactive {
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
    }

    let picked = row.selected;
    let p = ui.painter();
    let y = rect.center().y;
    let left = rect.left() + 16.;
    let right = rect.right() - 16.;
    let selected = motion::control(ui.ctx(), id.with("picked"), picked.is_some());
    p.rect_filled(
        rect.shrink2(vec2(4., 2.)),
        10.0,
        Color32::from_white_alpha((18. * hover + 10. * selected) as u8),
    );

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
        p.text(
            pos2(edge, y),
            Align2::LEFT_CENTER,
            label,
            sub_bold_font(12.2),
            ink,
        );
        text_width = edge - left - 16.;
    }
    let muted = muted_ink();
    let tertiary = tertiary_label();
    paint_line(
        p,
        pos2(left, y - 9.),
        Align2::LEFT_CENTER,
        &row.title,
        bold_font(13.1),
        if blocked { tertiary } else { WHITE },
        text_width,
    );
    let detail = row.blocked.as_deref().unwrap_or(row.detail);
    paint_line(
        p,
        pos2(left, y + 9.),
        Align2::LEFT_CENTER,
        detail,
        reg_font(12.),
        if blocked { tertiary } else { muted },
        text_width,
    );

    let display = match picked {
        Some(Pick::Set(i)) => Some(i),
        _ => active,
    };
    if dropdown {
        choice(
            ui,
            Rect::from_min_size(pos2(right - 132., y - 14.), vec2(132., 28.)),
            id,
            row,
            display,
            interactive,
        );
    } else if custom && !undo && !blocked && display.is_none() {
        p.text(
            pos2(right, y),
            Align2::RIGHT_CENTER,
            "Mixed",
            sub_bold_font(12.2),
            muted,
        );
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
        let t = motion::control(ui.ctx(), id.with("switch"), on);
        switch(
            ui,
            id,
            pos2(right - 26., y),
            t,
            hot && clickable,
            down && clickable,
            clickable,
        );
    }
    before != row.selected
}
